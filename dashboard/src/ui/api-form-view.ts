// The API form (docs/design/spec-editor.md#structured-forms): native, labeled controls for each path of an OpenAPI file,
// its operations, their parameters, request body and responses, and the schema each carries, inline or a reference to a
// model. As in the model form, a control asks for a change when it is committed, the editor turns it into a small
// replacement of the text and applies it to the one text box, then paints the form again from the new text. Servers,
// security and webhooks are shown and kept, not edited.
import {
  LOCATIONS,
  mediaProblem,
  METHODS,
  paramProblem,
  pathProblem,
  requiredEdit,
  schemaEdit,
  schemaValue,
  schemaWords,
  statusProblem,
  textEdit,
  type ApiEdit,
  type ApiForm,
  type Body,
  type Media,
  type Operation,
  type Param,
  type PathForm,
  type Response,
  type Schema,
} from '../api-form.ts';
import { byFocus, fill, h } from './dom.ts';

export interface ApiFormHandlers {
  /** Applies a change; `focus` names the control to put the keyboard back on after the form is painted again. */
  apply(edit: ApiEdit, focus: string): void;
  undo(): void;
  redo(): void;
  say(text: string): void;
}

type Choice = { value: string; label: string };

let ids = 0;

export function apiFormView(on: ApiFormHandlers) {
  const n = ++ids;
  let uid = 0;
  const id = (what: string) => `af-${n}-${what}-${++uid}`;
  const undo = h('button', { type: 'button', class: 'button small', 'data-focus': 'form-undo', onclick: () => on.undo() }, 'Undo');
  const redo = h('button', { type: 'button', class: 'button small', 'data-focus': 'form-redo', onclick: () => on.redo() }, 'Redo');
  const note = h('p', { class: 'muted small' });
  const body = h('fieldset', { class: 'model-form-body' });
  const el = h('div', { class: 'model-form api-form', role: 'region', 'aria-label': 'Form', hidden: true },
    h('div', { class: 'editor-bar', role: 'group', 'aria-label': 'Form history' }, undo, redo),
    note, body);

  const muted = (text: string) => h('p', { class: 'muted small' }, text);

  function textBox(label: string, value: string, key: string, change: (v: string) => void, lock?: string, hint?: string): HTMLElement {
    if (lock) return h('div', { class: 'mf-control' }, h('span', { class: 'af-label' }, label), muted(`${value ? `${value}. ` : ''}Change it in Text mode. ${lock}`));
    const box = h('input', { type: 'text', id: id('text'), 'data-focus': key, value, autocomplete: 'off', spellcheck: 'false' });
    const help = hint ? h('span', { class: 'muted small', id: id('hint') }, hint) : null;
    if (help) box.setAttribute('aria-describedby', help.id);
    box.addEventListener('change', () => change(box.value));
    return h('div', { class: 'mf-control' }, h('label', { for: box.id }, label), box, help);
  }

  function select(label: string, value: string, key: string, options: readonly Choice[], change: (v: string) => void): HTMLElement {
    const sel = h('select', { id: id('sel'), 'data-focus': key }, ...options.map((o) => h('option', { value: o.value }, o.label)));
    sel.value = value;
    sel.addEventListener('change', () => change(sel.value));
    return h('div', { class: 'mf-control' }, h('label', { for: sel.id }, label), sel);
  }

  function check(label: string, on_: boolean, key: string, change: (v: boolean) => void): HTMLElement {
    const box = h('input', { type: 'checkbox', id: id('req'), 'data-focus': key });
    box.checked = on_;
    box.addEventListener('change', () => change(box.checked));
    return h('div', { class: 'mf-control mf-check' }, box, h('label', { for: box.id }, label));
  }

  function button(label: string, key: string, act: () => void, aria?: string): HTMLButtonElement {
    const b = h('button', { type: 'button', class: 'button small ghost', 'data-focus': key }, label);
    if (aria) b.setAttribute('aria-label', aria);
    b.addEventListener('click', act);
    return b;
  }

  /** A row of a text box and a button that adds what the box names; Enter in the box adds too. */
  function adder(label: string, button_: string, key: string, start: string, add: (v: string, box: HTMLInputElement) => void, extra?: HTMLElement): HTMLElement {
    const box = h('input', { type: 'text', id: id('add'), 'data-focus': key, value: start, autocomplete: 'off', spellcheck: 'false' });
    const go = h('button', { type: 'button', class: 'button small' }, button_);
    const run = () => add(box.value.trim(), box);
    go.addEventListener('click', run);
    box.addEventListener('keydown', (e) => {
      if (e.key === 'Enter') (e.preventDefault(), run());
    });
    return h('div', { class: 'mf-add', role: 'group', 'aria-label': button_ },
      h('div', { class: 'mf-control' }, h('label', { for: box.id }, label), box), extra ?? null, go);
  }

  /** The schema control: a type written here, a schema of this file, or a linked model. */
  function schemaControl(label: string, s: Schema | undefined, pointer: string, key: string, choices: readonly Choice[]): HTMLElement {
    if (s?.lock) return h('div', { class: 'mf-control' }, h('span', { class: 'af-label' }, label), muted(`${schemaWords(s)}. Change it in Text mode. ${s.lock}`));
    if (s?.type_lock) return h('div', { class: 'mf-control' }, h('span', { class: 'af-label' }, label), muted(`${schemaWords(s)}. ${s.type_lock}`));
    const now = schemaValue(s);
    // A schema with fields of its own keeps them: only its type is offered, and the reason says why.
    const opts = s?.replace_lock ? choices.filter((c) => c.value.startsWith('type:')) : choices;
    const all = [{ value: '', label: 'None' }, ...opts, ...(now && !opts.some((c) => c.value === now) ? [{ value: now, label: `${now.replace(/^(ref|type):/, '')}, as written` }] : [])];
    const control = select(label, now, key, all, (v) => {
      const e = schemaEdit(s, pointer, v);
      if (e) on.apply(e, key);
    });
    const extra = s?.replace_lock ? muted(`${schemaWords(s)}. ${s.replace_lock}`) : s?.type === 'array' ? muted(`Each item: ${schemaWords(s).replace(/^list of /, '')}. Change that in Text mode.`) : null;
    return h('div', { class: 'mf-control' }, control, extra);
  }

  function param(p: Param, list: readonly Param[], choices: readonly Choice[]): HTMLElement {
    const k = (what: string) => `param|${p.pointer}|${what}`;
    const legend = h('legend', {}, p.name ? `${p.name}, in the ${p.in ?? '?'}` : (p.ref ?? 'Parameter'), p.required ? h('span', { class: 'mf-required' }, ' required') : null);
    const remove = button('Remove', k('remove'), () => on.apply({ op: 'remove', pointer: p.pointer }, ''), `Remove the parameter ${p.name ?? p.ref ?? ''}`);
    if (p.lock) return h('fieldset', { class: 'mf-field' }, legend, muted(`The form leaves this parameter to Text mode. ${p.lock}`));
    if (p.ref) return h('fieldset', { class: 'mf-field' }, legend, muted(`Defined at ${p.ref}. Change it there, or in Text mode.`), remove);
    const locked = p.locked ?? {};
    return h('fieldset', { class: 'mf-field' }, legend,
      h('div', { class: 'mf-grid' },
        textBox('Name', p.name ?? '', k('name'), (v) => {
          if (v.trim() === (p.name ?? '')) return;
          const why = paramProblem(v, p.in ?? '', list);
          if (why) return on.say(why);
          on.apply({ op: 'set', pointer: `${p.pointer}/name`, value: v.trim() }, k('name'));
        }, locked.name),
        locked.in
          ? textBox('Where', p.in ?? '', k('in'), () => undefined, locked.in)
          : select('Where', p.in ?? '', k('in'), LOCATIONS.map((l) => ({ value: l, label: l })), (v) => on.apply({ op: 'set', pointer: `${p.pointer}/in`, value: v }, k('in'))),
        locked.required
          ? textBox('Required', String(p.required), k('required'), () => undefined, locked.required)
          : check('Required', p.required, k('required'), (v) => on.apply(requiredEdit(p.pointer, v), k('required'))),
        textBox('Description', p.description ?? '', k('description'), (v) => {
          const e = textEdit(`${p.pointer}/description`, p.description, v, false);
          if (e) on.apply(e, k('description'));
        }, locked.description),
        schemaControl('Schema', p.schema, `${p.pointer}/schema`, k('schema'), choices)),
      p.kept.length ? muted(`Also has ${p.kept.join(', ')}. Change those in Text mode.`) : null,
      remove);
  }

  function params(at: string, list: readonly Param[], choices: readonly Choice[], whose: string): HTMLElement {
    const where = h('select', { id: id('in') }, ...LOCATIONS.map((l) => h('option', { value: l }, l)));
    return h('div', { class: 'af-group' },
      h('h5', {}, `Parameters${whose}`),
      list.length ? list.map((p) => param(p, list, choices)) : muted('None.'),
      adder('New parameter name', 'Add parameter', `add-param|${at}`, '', (v, box) => {
        const why = paramProblem(v, where.value, list);
        if (why) return (on.say(why), box.focus());
        on.apply({ op: 'add_parameter', at, name: v, in: where.value }, `param|${at}/parameters/${list.length}|name`);
      }, h('div', { class: 'mf-control' }, h('label', { for: where.id }, 'Where'), where)));
  }

  function media(m: Media, choices: readonly Choice[], whose: string): HTMLElement {
    const remove = button('Remove', `media|${m.pointer}|remove`, () => on.apply({ op: 'remove', pointer: m.pointer }, ''), `Remove the ${m.media} body of ${whose}`);
    if (m.lock) return h('div', { class: 'af-media' }, h('p', { class: 'small' }, h('code', {}, m.media)), muted(`Change it in Text mode. ${m.lock}`));
    return h('div', { class: 'af-media', role: 'group', 'aria-label': `${m.media} body of ${whose}` },
      schemaControl(`Schema of ${m.media}`, m.schema, `${m.pointer}/schema`, `media|${m.pointer}|schema`, choices),
      remove);
  }

  function contentAdder(at: string, content: readonly Media[], whose: string): HTMLElement {
    return adder('Media type', `Add a body to ${whose}`, `add-media|${at}`, content.length ? '' : 'application/json', (v, box) => {
      const why = mediaProblem(v, content.map((c) => c.media));
      if (why) return (on.say(why), box.focus());
      on.apply({ op: 'add_content', at, media: v }, `media|${at}/content/${v.replace(/~/g, '~0').replace(/\//g, '~1')}|schema`);
    });
  }

  function requestBody(op: Operation, b: Body | undefined, choices: readonly Choice[]): HTMLElement {
    const head = h('h5', {}, 'Request body');
    if (!b) {
      return h('div', { class: 'af-group' }, head, muted('None.'),
        adder('Media type', `Add a request body to ${op.key}`, `add-body|${op.pointer}`, 'application/json', (v, box) => {
          const why = mediaProblem(v, []);
          if (why) return (on.say(why), box.focus());
          on.apply({ op: 'add_body', at: op.pointer, media: v }, `media|${op.pointer}/requestBody/content/${v.replace(/~/g, '~0').replace(/\//g, '~1')}|schema`);
        }));
    }
    const remove = button('Remove request body', `body|${b.pointer}|remove`, () => on.apply({ op: 'remove', pointer: b.pointer }, `add-body|${op.pointer}`), `Remove the request body of ${op.key}`);
    if (b.lock) return h('div', { class: 'af-group' }, head, muted(`The form leaves it to Text mode. ${b.lock}`));
    if (b.ref) return h('div', { class: 'af-group' }, head, muted(`Defined at ${b.ref}. Change it there, or in Text mode.`), remove);
    const locked = b.locked ?? {};
    const whose = `the request of ${op.key}`;
    return h('div', { class: 'af-group' }, head,
      h('div', { class: 'mf-grid' },
        locked.required ? textBox('Required', String(b.required), `body|${b.pointer}|required`, () => undefined, locked.required) : check('Required', b.required, `body|${b.pointer}|required`, (v) => on.apply(requiredEdit(b.pointer, v), `body|${b.pointer}|required`)),
        textBox('Description', b.description ?? '', `body|${b.pointer}|description`, (v) => {
          const e = textEdit(`${b.pointer}/description`, b.description, v, false);
          if (e) on.apply(e, `body|${b.pointer}|description`);
        }, locked.description)),
      b.content.map((m) => media(m, choices, whose)),
      contentAdder(b.pointer, b.content, whose),
      remove);
  }

  function response(op: Operation, r: Response, choices: readonly Choice[]): HTMLElement {
    const k = (what: string) => `resp|${r.pointer}|${what}`;
    const legend = h('legend', {}, `Response ${r.status}`);
    const remove = button(`Remove ${r.status}`, k('remove'), () => on.apply({ op: 'remove', pointer: r.pointer }, `add-resp|${op.pointer}`), `Remove the ${r.status} response of ${op.key}`);
    if (r.lock) return h('fieldset', { class: 'mf-field' }, legend, muted(`The form leaves this response to Text mode. ${r.lock}`));
    if (r.ref) return h('fieldset', { class: 'mf-field' }, legend, muted(`Defined at ${r.ref}. Change it there, or in Text mode.`), remove);
    const whose = `the ${r.status} response of ${op.key}`;
    return h('fieldset', { class: 'mf-field' }, legend,
      textBox('Description', r.description ?? '', k('description'), (v) => {
        if (!v.trim()) return on.say('A response has a description.');
        const e = textEdit(`${r.pointer}/description`, r.description, v, false);
        if (e) on.apply(e, k('description'));
      }, r.locked?.description),
      r.content.map((m) => media(m, choices, whose)),
      contentAdder(r.pointer, r.content, whose),
      remove);
  }

  function operation(path: PathForm, op: Operation, choices: readonly Choice[]): HTMLElement {
    const k = (what: string) => `op|${op.pointer}|${what}`;
    const legend = h('legend', {}, op.key);
    if (op.lock) return h('fieldset', { class: 'mf-field af-op' }, legend, muted(`The form leaves this operation to Text mode. ${op.lock}`));
    const locked = op.locked ?? {};
    const text = (label: string, key: 'summary' | 'operationId' | 'description', hint?: string) =>
      textBox(label, op[key] ?? '', k(key), (v) => {
        const e = textEdit(`${op.pointer}/${key}`, op[key], v, key !== 'description');
        if (e) on.apply(e, k(key));
      }, locked[key], hint);
    const remove = button(`Remove ${op.key}`, k('remove'), () => on.apply({ op: 'remove_operation', path: path.path, method: op.method }, path.ops.length > 1 ? `add-op|${path.path}` : 'add-op|path'), undefined);
    return h('fieldset', { class: 'mf-field af-op' }, legend,
      h('div', { class: 'mf-grid' }, text('Summary', 'summary'), text('Operation id', 'operationId', 'A name for code, such as listOrders.'), text('Description', 'description')),
      params(op.pointer, op.params, choices, ' of this operation'),
      requestBody(op, op.body, choices),
      h('div', { class: 'af-group' }, h('h5', {}, 'Responses'),
        op.responses.length ? op.responses.map((r) => response(op, r, choices)) : muted('None yet. An operation lists at least one.'),
        adder('Status', `Add a response to ${op.key}`, `add-resp|${op.pointer}`, op.responses.length ? '' : '200', (v, box) => {
          const why = statusProblem(v, op.responses.map((r) => r.status));
          if (why) return (on.say(why), box.focus());
          on.apply({ op: 'add_response', at: op.pointer, status: v }, `resp|${op.pointer}/responses/${v}|description`);
        })),
      op.kept.length ? muted(`Also has ${op.kept.join(', ')}. Change those in Text mode.`) : null,
      remove);
  }

  function pathSection(p: PathForm, all: readonly string[], choices: readonly Choice[]): HTMLElement {
    const head = h('h4', {}, p.path);
    if (p.lock) return h('section', { class: 'mf-schema' }, head, muted(`The form leaves this path to Text mode. ${p.lock}`));
    const rename = textBox('Path', p.path, `path|${p.pointer}|name`, (v) => {
      const to = v.trim();
      if (to === p.path) return;
      const why = pathProblem(to, all);
      if (why) return on.say(why);
      on.apply({ op: 'rename_path', from: p.path, to }, `path|/paths/${to.replace(/~/g, '~0').replace(/\//g, '~1')}|name`);
    }, undefined, 'Write a parameter in braces, as in /orders/{id}.');
    return h('section', { class: 'mf-schema', 'aria-label': `Path ${p.path}` }, head,
      rename,
      p.params.length ? params(p.pointer, p.params, choices, ' shared by every operation here') : null,
      p.ops.map((op) => operation(p, op, choices)),
      p.ops.length < METHODS.length ? addOperation(p.path, p.ops.map((o) => o.method), all, `the path ${p.path}`) : null,
      p.kept.length ? muted(`Also has ${p.kept.join(', ')}. Change those in Text mode.`) : null);
  }

  /** Adds an operation: to the path given, or to a new path the person names. */
  function addOperation(path: string | null, taken: readonly string[], all: readonly string[], whose: string): HTMLElement {
    const method = h('select', { id: id('method') }, ...METHODS.filter((m) => !taken.includes(m)).map((m) => h('option', { value: m }, m.toUpperCase())));
    const methodField = h('div', { class: 'mf-control' }, h('label', { for: method.id }, 'Method'), method);
    if (path !== null) {
      const go = h('button', { type: 'button', class: 'button small', 'data-focus': `add-op|${path}` }, `Add an operation to ${path}`);
      go.addEventListener('click', () => on.apply({ op: 'add_operation', path, method: method.value }, `op|/paths/${path.replace(/~/g, '~0').replace(/\//g, '~1')}/${method.value}|summary`));
      return h('div', { class: 'mf-add', role: 'group', 'aria-label': `New operation of ${whose}` }, methodField, go);
    }
    return adder('New path', 'Add operation', 'add-op|path', '/', (v, box) => {
      const why = pathProblem(v, all);
      if (why) return (on.say(why), box.focus());
      on.apply({ op: 'add_operation', path: v, method: method.value }, `op|/paths/${v.replace(/~/g, '~0').replace(/\//g, '~1')}/${method.value}|summary`);
    }, methodField);
  }

  /** Paints the form from the text's reading. `locked` is the reason editing is off, or ''. */
  function paint(read: { form: ApiForm } | { error: string }, choices: readonly Choice[], locked: string): void {
    if ('error' in read) {
      note.textContent = read.error;
      body.replaceChildren();
      body.hidden = true;
      return;
    }
    const f = read.form;
    note.textContent = locked || 'Each change is made in the text, so undo and redo cover the form and the text alike. Problems are checked for the fields this editor edits; the repo’s own checks can find more.';
    body.hidden = false;
    body.disabled = Boolean(locked);
    const all = f.paths.map((p) => p.path);
    const about = [f.title, f.version ? `OpenAPI ${f.version}` : 'no OpenAPI version'].filter(Boolean).join(', ');
    fill(body,
      h('legend', { class: 'sr-only' }, 'Paths'),
      h('p', { class: 'small' }, about),
      ...(f.lock ? [muted(`The form leaves the paths to Text mode. ${f.lock}`)] : f.paths.map((p) => pathSection(p, all, choices))),
      f.lock ? null : h('section', { class: 'mf-schema', 'aria-label': 'New path' }, h('h4', {}, 'New path'), addOperation(null, [], all, 'a new path')),
      ...f.shown.map((s) => h('section', { class: 'mf-schema af-shown', 'aria-label': s.key }, h('h4', {}, s.key),
        muted('Shown and kept as written. Change it in Text mode.'),
        h('ul', { class: 'plain-list small' }, ...s.lines.map((l) => h('li', {}, l))),
        s.more ? muted(`And ${s.more} more.`) : null)),
      f.kept.length ? muted(`Also has ${f.kept.join(', ')}. Change those in Text mode.`) : null);
    for (const b of [undo, redo]) {
      if (locked) b.setAttribute('aria-disabled', 'true');
      else b.removeAttribute('aria-disabled');
    }
  }

  /** Puts the keyboard on the control named `key`, or on the first control when it is gone. */
  function focus(key?: string): void {
    const at = (key && byFocus(el, key)) || el.querySelector<HTMLElement>('input, select, button');
    at?.focus({ preventScroll: false });
  }

  return { el, paint, focus };
}
