import assert from 'node:assert/strict';
import { test } from 'node:test';
import { chordFor, COMMANDS, commandFor, displayChord, editorCommandFor, type KeyPress } from '../src/keys.ts';

const press = (key: string, more: Partial<KeyPress> = {}): KeyPress => ({ key, metaKey: false, ctrlKey: false, altKey: false, inText: false, ...more });

test('the palette opens with Cmd+K on a Mac and Ctrl+K elsewhere, and not with the other modifier', () => {
  assert.equal(commandFor(press('k', { metaKey: true }), true), 'palette');
  assert.equal(commandFor(press('k', { ctrlKey: true }), false), 'palette');
  assert.equal(commandFor(press('k', { ctrlKey: true }), true), undefined);
  assert.equal(commandFor(press('K', { metaKey: true, inText: true }), true), 'palette');
});

test('the common single keys mean what they mean in Linear and GitHub', () => {
  assert.equal(commandFor(press('j'), false), 'next');
  assert.equal(commandFor(press('k'), false), 'previous');
  assert.equal(commandFor(press('/'), false), 'search');
  assert.equal(commandFor(press('?'), false), 'help');
  assert.equal(commandFor(press('Escape'), false), 'close');
});

test('the board keys: V switches layout, h and l and the side arrows move across columns, F filters', () => {
  assert.equal(commandFor(press('v'), false), 'layout');
  assert.equal(commandFor(press('h'), false), 'left');
  assert.equal(commandFor(press('l'), false), 'right');
  assert.equal(commandFor(press('ArrowLeft'), false), 'left');
  assert.equal(commandFor(press('ArrowRight'), false), 'right');
  assert.equal(commandFor(press('f'), false), 'filter');
  // Side arrows move the caret in a field.
  for (const key of ['v', 'h', 'l', 'f', 'ArrowLeft', 'ArrowRight']) assert.equal(commandFor(press(key, { inText: true }), false), undefined, key);
  assert.deepEqual(displayChord('ArrowLeft', false), ['←']);
});

test('plain letters type into a text field instead of running commands', () => {
  for (const key of ['j', 'k', '/', '?']) assert.equal(commandFor(press(key, { inText: true }), false), undefined, key);
  assert.equal(commandFor(press('Escape', { inText: true }), false), 'close');
  assert.equal(commandFor(press('ArrowDown', { inText: true }), false), 'next');
});

test('Alt chords and unknown keys do nothing', () => {
  assert.equal(commandFor(press('j', { altKey: true }), false), undefined);
  assert.equal(commandFor(press('q'), false), undefined);
});

test('no key is bound to two commands', () => {
  const seen = new Map<string, string>();
  for (const c of COMMANDS) for (const k of c.keys) {
    // The editor reads its own keys only while it has focus, so it may reuse a page key (Esc).
    const slot = `${c.scope ?? 'page'}:${k.toLowerCase()}`;
    assert.ok(!seen.has(slot), `${k} is bound to ${seen.get(slot)} and ${c.id}`);
    seen.set(slot, c.id);
  }
});

test('Mod reads as the platform modifier', () => {
  assert.deepEqual(displayChord('Mod+K', true), ['⌘', 'K']);
  assert.deepEqual(displayChord('Mod+K', false), ['Ctrl', 'K']);
  assert.deepEqual(displayChord('Escape', false), ['Esc']);
});

test('labels read their chord from the registry', () => {
  assert.equal(chordFor('palette'), 'Mod+K');
  assert.equal(chordFor('help'), '?');
  assert.equal(chordFor('search'), '/');
  assert.equal(chordFor('theme'), '');
});

test('editor keys are read by the editor only, so the page never claims them', () => {
  assert.equal(commandFor(press('s', { metaKey: true }), true), undefined);
  assert.equal(commandFor(press('F8'), true), undefined);
  assert.equal(commandFor(press('Escape', { inText: true }), true), 'close');
  assert.equal(editorCommandFor({ key: 's', metaKey: true, ctrlKey: false, altKey: false }, true), 'docSave');
  assert.equal(editorCommandFor({ key: 'm', metaKey: true, ctrlKey: false, altKey: true }, true), 'docMode');
  assert.equal(editorCommandFor({ key: 'm', metaKey: true, ctrlKey: false, altKey: false }, true), undefined);
  assert.equal(editorCommandFor({ key: 'F8', metaKey: false, ctrlKey: false, altKey: false }, false), 'docProblem');
  assert.equal(editorCommandFor({ key: 'k', metaKey: true, ctrlKey: false, altKey: false }, true), undefined);
});
