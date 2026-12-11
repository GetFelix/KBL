// The model form (docs/design/spec-editor.md#forms-for-models): native, labeled controls for each schema of a model
// file and its fields. A control asks for a change when it is committed (on change, not on each key), the editor turns
// the change into a small replacement of the text and applies it to the one text box, then paints the form again from
// the new text. So the form never holds a copy of the schema, and undo is the text box's own.
import {
  enumEdit,
  enumText,
  itemsEdit,
  keywordEdit,
  nameProblem,
  TYPES,
  type Edit,
  type Field,
  type Form,
  type SchemaForm,
} from '../model-form.ts';
import { byFocus, h } from './dom.ts';

export interface ModelFormHandlers {
  /** Applies a change; `focus` names the control to put the keyboard back on after the form is painted again. */
  apply(edit: Edit, focus: string): void;
  undo(): void;
  redo(): void;
  say(text: string): void;
}

type Choice = { value: string; label: string };

let ids = 0;

export function modelFormView(on: ModelFormHandlers) {
  const n = ++ids;
  let uid = 0;
  const id = (what: string) => `mf-${n}-${what}-${++uid}`;
  const undo = h('button', { type: 'button', class: 'button small', 'data-focus': 'form-undo', onclick: () => on.undo() }, 'Undo');
  const redo = h('button', { type: 'button', class: 'button small', 'data-focus': 'form-redo', onclick: () => on.redo() }, 'Redo');
  const note = h('p', { class: 'muted small' });
  const body = h('fieldset', { class: 'model-form-body' });
  const el = h('div', { class: 'model-form', role: 'region', 'aria-label': 'Form', hidden: true },
    h('div', { class: 'editor-bar', role: 'group', 'aria-label': 'Form history' }, undo, redo),
    note, body);

  function typeSelect(label: string, value: string | undefined, key: string, change: (v: string) => void, none = 'Not set'): HTMLElement {
    const sel = h('select', { id: id('type'), 'data-focus': key },
      h('option', { value: '' }, none), ...TYPES.map((t) => h('option', { value: t }, t)));
    sel.value = value ?? '';
    sel.addEventListener('change', () => change(sel.value));
    return h('div', { class: 'mf-control' }, h('label', { for: sel.id }, label), sel);
  }

  function textBox(label: string, value: string, key: string, change: (v: string) => void, hint?: string): HTMLElement {
    const box = h('input', { type: 'text', id: id('text'), 'data-focus': key, value, autocomplete: 'off', spellcheck: 'false' });
    const help = hint ? h('span', { class: 'muted small', id: id('hint') }, hint) : null;
    if (help) box.setAttribute('aria-describedby', help.id);
    box.addEventListener('change', () => change(box.value));
    return h('div', { class: 'mf-control' }, h('label', { for: box.id }, label), box, help);
  }

  function refSelect(f: Field, key: string, choices: readonly Choice[]): HTMLElement {
    const sel = h('select', { id: id('ref'), 'data-focus': key }, h('option', { value: '' }, 'Nothing'));
    const all = f.ref && !choices.some((c) => c.value === f.ref) ? [...choices, { value: f.ref, label: `${f.ref}, as written` }] : choices;
    for (const c of all) sel.append(h('option', { value: c.value }, c.label));
    sel.value = f.ref ?? '';
    sel.addEventListener('change', () => {
      const e = keywordEdit(f, '$ref', sel.value);
      if (e) on.apply(e, key);
    });
    return h('div', { class: 'mf-control' }, h('label', { for: sel.id }, 'Refers to'), sel);
  }

  function field(s: SchemaForm, f: Field, choices: readonly Choice[]): HTMLElement {
    const k = (what: string) => `field|${s.pointer}|${f.name}|${what}`;
    const legend = h('legend', {}, f.name, f.required ? h('span', { class: 'mf-required' }, ' required') : null);
    if (f.lock) {
      return h('fieldset', { class: 'mf-field', disabled: true }, legend, h('p', { class: 'muted small' }, `The form leaves this field to Text mode. ${f.lock}`));
    }
    const set = (keyword: 'description' | 'format' | 'type', what: string) => (v: string) => {
      const e = keywordEdit(f, keyword, v);
      if (e) on.apply(e, k(what));
    };
    const rename = textBox('Name', f.name, k('name'), (v) => {
      if (v === f.name) return;
      const why = nameProblem(v, s.fields.map((x) => x.name));
      if (why) return on.say(why);
      on.apply({ op: 'rename_field', schema: s.pointer, from: f.name, to: v }, `field|${s.pointer}|${v}|name`);
    });
    const reqId = id('req');
    const req = h('input', { type: 'checkbox', id: reqId, 'data-focus': k('required') });
    req.checked = f.required;
    req.addEventListener('change', () => on.apply({ op: 'required', schema: s.pointer, name: f.name, on: req.checked }, k('required')));
    const type = f.type_lock
      ? h('p', { class: 'muted small' }, f.type_lock)
      : typeSelect('Type', f.type, k('type'), set('type', 'type'));
    const allowed = f.enum_lock
      ? h('p', { class: 'muted small' }, `Allowed values: ${f.enum_lock}`)
      : textBox('Allowed values', enumText(f.enum), k('enum'), (v) => {
          const e = enumEdit(f, v);
          if (e) on.apply(e, k('enum'));
        }, 'Separate them with commas. Leave it empty for any value.');
    const items = f.type === 'array'
      ? f.items_ref
        ? h('p', { class: 'muted small' }, `Each item refers to ${f.items_ref}.`)
        : typeSelect('Type of each item', f.items_type, k('items'), (v) => {
            const e = itemsEdit(f, v);
            if (e) on.apply(e, k('items'));
          }, 'Any')
      : null;
    const remove = h('button', { type: 'button', class: 'button small ghost', 'data-focus': k('remove') }, `Remove ${f.name}`);
    remove.addEventListener('click', () => on.apply({ op: 'remove_field', schema: s.pointer, name: f.name }, `add|${s.pointer}|name`));
    return h('fieldset', { class: 'mf-field' }, legend,
      h('div', { class: 'mf-grid' },
        rename,
        type,
        h('div', { class: 'mf-control mf-check' }, req, h('label', { for: reqId }, 'Required')),
        textBox('Description', f.description ?? '', k('description'), set('description', 'description')),
        f.type === 'string' || f.format ? textBox('Format', f.format ?? '', k('format'), set('format', 'format'), 'For example date-time, email or uri.') : null,
        allowed,
        refSelect(f, k('ref'), choices),
        items),
      f.kept.length ? h('p', { class: 'muted small' }, `Also has ${f.kept.join(', ')}. Change those in Text mode.`) : null,
      remove);
  }

  function addField(s: SchemaForm): HTMLElement {
    const whose = s.pointer === '' ? 'the whole file' : s.name;
    const name = h('input', { type: 'text', id: id('new'), 'data-focus': `add|${s.pointer}|name`, autocomplete: 'off', spellcheck: 'false' });
    const type = h('select', { id: id('newtype') }, ...TYPES.map((t) => h('option', { value: t }, t)));
    const go = h('button', { type: 'button', class: 'button small' }, `Add field to ${whose}`);
    const add = () => {
      const why = nameProblem(name.value, s.fields.map((x) => x.name));
      if (why) return (on.say(why), name.focus());
      on.apply({ op: 'add_field', schema: s.pointer, name: name.value, type: type.value }, `field|${s.pointer}|${name.value}|type`);
    };
    go.addEventListener('click', add);
    name.addEventListener('keydown', (e) => {
      if (e.key === 'Enter') (e.preventDefault(), add());
    });
    return h('div', { class: 'mf-add', role: 'group', 'aria-label': `New field of ${whose}` },
      h('div', { class: 'mf-control' }, h('label', { for: name.id }, 'New field name'), name),
      h('div', { class: 'mf-control' }, h('label', { for: type.id }, 'Its type'), type),
      go);
  }

  function schema(s: SchemaForm, choices: readonly Choice[]): HTMLElement {
    const head = h('h4', {}, s.pointer === '' ? 'The whole file' : s.name);
    if (s.lock) return h('section', { class: 'mf-schema' }, head, h('p', { class: 'muted small' }, `The form leaves this schema to Text mode. ${s.lock}`));
    const describe = textBox('Description', s.description ?? '', `schema|${s.pointer}|description`, (v) => {
      if ((s.description ?? '') === v) return;
      on.apply(v ? { op: 'set', pointer: `${s.pointer}/description`, value: v } : { op: 'remove', pointer: `${s.pointer}/description` }, `schema|${s.pointer}|description`);
    });
    const combos = s.combos.map((c) => h('p', { class: 'small' }, `${c.keyword}: ${c.members.map((m) => m.label).join(', ') || 'none'}. Change it in Text mode.`));
    const objectish = !s.type || s.type === 'object';
    return h('section', { class: 'mf-schema' }, head,
      describe,
      s.type && s.type !== 'object' ? h('p', { class: 'small' }, `Type: ${s.type}.`) : null,
      ...s.fields.map((f) => field(s, f, choices)),
      objectish ? addField(s) : null,
      ...combos,
      s.kept.length ? h('p', { class: 'muted small' }, `Also has ${s.kept.join(', ')}. Change those in Text mode.`) : null);
  }

  function addDef(form: Form): HTMLElement {
    const name = h('input', { type: 'text', id: id('def'), 'data-focus': 'add-def', autocomplete: 'off', spellcheck: 'false' });
    const type = h('select', { id: id('deftype') }, ...TYPES.map((t) => h('option', { value: t }, t)));
    type.value = 'object';
    const go = h('button', { type: 'button', class: 'button small' }, 'Add definition');
    const taken = form.schemas.filter((s) => s.pointer !== '').map((s) => s.name);
    const add = () => {
      const why = nameProblem(name.value, taken).replace('field', 'definition');
      if (why) return (on.say(why), name.focus());
      on.apply({ op: 'add_def', name: name.value, type: type.value }, `schema|/${form.defs_table}/${name.value.replace(/~/g, '~0').replace(/\//g, '~1')}|description`);
    };
    go.addEventListener('click', add);
    name.addEventListener('keydown', (e) => {
      if (e.key === 'Enter') (e.preventDefault(), add());
    });
    return h('section', { class: 'mf-schema', 'aria-label': 'New definition' },
      h('h4', {}, 'New definition'),
      h('div', { class: 'mf-add' },
        h('div', { class: 'mf-control' }, h('label', { for: name.id }, 'Name'), name),
        h('div', { class: 'mf-control' }, h('label', { for: type.id }, 'Type'), type),
        go));
  }

  /** Paints the form from the text's reading. `locked` is the reason editing is off, or ''. */
  function paint(read: { form: Form } | { error: string }, choices: readonly Choice[], locked: string): void {
    if ('error' in read) {
      note.textContent = read.error;
      body.replaceChildren();
      body.hidden = true;
      return;
    }
    note.textContent = locked || 'Each change is made in the text, so undo and redo cover the form and the text alike. Problems are checked for the fields this editor edits; the repo’s own checks can find more.';
    body.hidden = false;
    body.disabled = Boolean(locked);
    body.replaceChildren(h('legend', { class: 'sr-only' }, 'Schemas'), ...read.form.schemas.map((s) => schema(s, choices)), addDef(read.form));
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
