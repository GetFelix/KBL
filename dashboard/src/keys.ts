// The one shortcut registry. The key handler, the command palette and the `?`
// overlay all read it, so a key cannot be listed in one place and work differently
// in another. Keys follow Linear and GitHub (docs/design/dashboard-ux.md).

export type CommandId =
  | 'palette'
  | 'help'
  | 'spend'
  | 'workers'
  | 'metrics'
  | 'prices'
  | 'sources'
  | 'search'
  | 'next'
  | 'previous'
  | 'open'
  | 'close'
  | 'first'
  | 'last'
  | 'left'
  | 'right'
  | 'layout'
  | 'filter'
  | 'clearFilters'
  | 'groupBy'
  | 'collapseGroups'
  | 'expandGroups'
  | 'saveView'
  | 'density'
  | 'children'
  | 'theme'
  | 'view-home'
  | 'view-all'
  | 'view-inbox'
  | 'view-blocked'
  | 'view-features'
  | 'goFeature'
  | 'commitDecision'
  | 'publishSpec'
  | 'proposeDecision'
  | 'featureGraph'
  | 'linkProposals'
  | 'flowcharts'
  | 'mark'
  | 'markAll'
  | 'clearMarks'
  | 'accept'
  | 'closeItems'
  | 'flag'
  | 'unflag'
  | 'assign'
  | 'needs'
  | 'redo'
  | 'undo'
  | 'signIn'
  | 'docSave'
  | 'docMode'
  | 'docProblem'
  | 'docProblems'
  | 'docDiscard'
  | 'docLink'
  | 'docLeave';

export interface Command {
  id: CommandId;
  /** What the palette and the overlay show. */
  label: string;
  group: 'Navigation' | 'View' | 'Actions' | 'Editor' | 'General';
  /** Key chords as shown to people: `Mod` is Cmd on a Mac and Ctrl elsewhere. Empty for palette-only commands. */
  keys: string[];
  /** `editor` commands run only while the artifact editor is open, and its own key handler reads them, not the page's. */
  scope?: 'editor';
}

export const COMMANDS: readonly Command[] = [
  { id: 'palette', label: 'Open the command palette', group: 'General', keys: ['Mod+K'] },
  { id: 'help', label: 'Show keyboard shortcuts', group: 'General', keys: ['?'] },
  { id: 'search', label: 'Search items', group: 'Navigation', keys: ['/'] },
  { id: 'next', label: 'Next item', group: 'Navigation', keys: ['J', 'ArrowDown'] },
  { id: 'previous', label: 'Previous item', group: 'Navigation', keys: ['K', 'ArrowUp'] },
  { id: 'first', label: 'First item', group: 'Navigation', keys: ['Home'] },
  { id: 'last', label: 'Last item', group: 'Navigation', keys: ['End'] },
  { id: 'left', label: 'Previous column on the board', group: 'Navigation', keys: ['H', 'ArrowLeft'] },
  { id: 'right', label: 'Next column on the board', group: 'Navigation', keys: ['L', 'ArrowRight'] },
  { id: 'open', label: 'Open the selected item', group: 'Navigation', keys: ['Enter'] },
  { id: 'close', label: 'Close, or clear the search', group: 'Navigation', keys: ['Escape'] },
  { id: 'spend', label: 'Show spend', group: 'View', keys: [] },
  { id: 'workers', label: 'Show supervisors and their workers', group: 'View', keys: [] },
  { id: 'metrics', label: 'Show metrics', group: 'View', keys: [] },
  { id: 'prices', label: 'Models and prices', group: 'View', keys: [] },
  { id: 'view-home', label: 'Go home: the flow, your queue and the agents working', group: 'View', keys: ['O'] },
  { id: 'sources', label: 'Settings: Sources', group: 'View', keys: [] },
  { id: 'view-all', label: 'Show all work', group: 'View', keys: [] },
  { id: 'view-inbox', label: 'Show what needs you', group: 'View', keys: [] },
  { id: 'view-blocked', label: 'Show blocked work', group: 'View', keys: [] },
  // A two-key sequence, read by main.ts; `commandFor` never matches it.
  { id: 'view-features', label: 'Show features', group: 'View', keys: ['G then F'] },
  { id: 'goFeature', label: 'Go to feature', group: 'View', keys: [] },
  { id: 'layout', label: 'Switch list and board', group: 'View', keys: ['V'] },
  { id: 'filter', label: 'Filter items', group: 'View', keys: ['F'] },
  { id: 'groupBy', label: 'Group by', group: 'View', keys: ['G'] },
  { id: 'collapseGroups', label: 'Collapse all groups', group: 'View', keys: [] },
  { id: 'expandGroups', label: 'Expand all groups', group: 'View', keys: [] },
  { id: 'clearFilters', label: 'Clear all filters', group: 'View', keys: [] },
  { id: 'saveView', label: 'Save this view', group: 'View', keys: [] },
  { id: 'children', label: 'Show child work as cards or under its root', group: 'View', keys: ['C'] },
  { id: 'density', label: 'Switch comfortable and compact density', group: 'View', keys: [] },
  { id: 'theme', label: 'Switch light and dark theme', group: 'View', keys: [] },
  { id: 'mark', label: 'Select or unselect the item', group: 'Actions', keys: ['X'] },
  { id: 'markAll', label: 'Select every item shown', group: 'Actions', keys: [] },
  { id: 'clearMarks', label: 'Clear the selection', group: 'Actions', keys: [] },
  { id: 'accept', label: 'Accept the selected items', group: 'Actions', keys: [] },
  { id: 'closeItems', label: 'Close the selected items', group: 'Actions', keys: [] },
  { id: 'flag', label: 'Flag the selected items for a person', group: 'Actions', keys: [] },
  { id: 'unflag', label: 'Unflag the selected items', group: 'Actions', keys: [] },
  { id: 'assign', label: 'Assign the selected item', group: 'Actions', keys: ['A'] },
  { id: 'needs', label: 'Set what the selected item needs', group: 'Actions', keys: ['N'] },
  { id: 'redo', label: 'Redo the selected item from a decision', group: 'Actions', keys: ['R'] },
  { id: 'undo', label: 'Undo the last tier change', group: 'Actions', keys: ['Mod+Z'] },
  { id: 'commitDecision', label: 'Commit decision', group: 'Actions', keys: ['D'] },
  { id: 'publishSpec', label: 'Publish spec commit', group: 'Actions', keys: [] },
  { id: 'featureGraph', label: 'Show the dependency graph of this feature, or its overview', group: 'View', keys: [] },
  { id: 'proposeDecision', label: 'Propose a decision', group: 'Actions', keys: [] },
  { id: 'linkProposals', label: 'Show proposed links: what agents propose for this feature', group: 'View', keys: [] },
  { id: 'flowcharts', label: 'Show flowcharts: each bound step and the status of its items', group: 'View', keys: [] },
  { id: 'signIn', label: 'Sign in to the tracker', group: 'Actions', keys: [] },
  // The artifact editor. Typing, Mod+Z and Mod+Shift+Z are the text field's own and are not listed.
  { id: 'docSave', label: 'Save artifact as pull request', group: 'Editor', keys: ['Mod+S'], scope: 'editor' },
  { id: 'docMode', label: 'Switch the editor between text, form and preview', group: 'Editor', keys: ['Mod+Alt+M'], scope: 'editor' },
  { id: 'docProblem', label: 'Go to the next problem in the text', group: 'Editor', keys: ['F8'], scope: 'editor' },
  { id: 'docLeave', label: 'Leave the text and return to the page', group: 'Editor', keys: ['Escape'], scope: 'editor' },
  { id: 'docProblems', label: 'Show problems', group: 'Editor', keys: [], scope: 'editor' },
  { id: 'docDiscard', label: 'Discard draft', group: 'Editor', keys: [], scope: 'editor' },
  { id: 'docLink', label: 'Link artifact', group: 'Editor', keys: [], scope: 'editor' },
];

/** The first chord bound to a command, for labels outside the palette and the overlay. */
export function chordFor(id: CommandId): string {
  return COMMANDS.find((c) => c.id === id)?.keys[0] ?? '';
}

/** The parts of a KeyboardEvent the matcher reads, so tests need no DOM. */
export interface KeyPress {
  key: string;
  metaKey: boolean;
  ctrlKey: boolean;
  altKey: boolean;
  /** True when focus is in a text field, where plain letters must type. */
  inText: boolean;
}

function chordMatches(chord: string, press: KeyPress, mac: boolean): boolean {
  const parts = chord.split('+');
  const key = parts.pop() ?? '';
  const wantsMod = parts.includes('Mod');
  const mod = mac ? press.metaKey : press.ctrlKey;
  if (wantsMod !== mod || parts.includes('Alt') !== press.altKey) return false;
  // The other platform's modifier must be up, or Ctrl+K on a Mac would open the palette and eat Emacs keys.
  if (mac ? press.ctrlKey : press.metaKey) return false;
  return key.length === 1 ? press.key.toLowerCase() === key.toLowerCase() : press.key === key;
}

/** The command a key press runs, or undefined. Plain keys do nothing while typing, except Escape and arrows. */
export function commandFor(press: KeyPress, mac: boolean): CommandId | undefined {
  for (const c of COMMANDS) {
    if (c.scope) continue;
    for (const chord of c.keys) {
      const plain = !chord.includes('Mod+');
      if (press.inText && plain && !['Escape', 'ArrowDown', 'ArrowUp', 'Enter'].includes(chord)) continue;
      if (chordMatches(chord, press, mac)) return c.id;
    }
  }
  return undefined;
}

/** The editor command a key press runs. Only the editor's own key handler calls this, so keys in its text field work. */
export function editorCommandFor(press: Omit<KeyPress, 'inText'>, mac: boolean): CommandId | undefined {
  for (const c of COMMANDS) {
    if (c.scope !== 'editor') continue;
    for (const chord of c.keys) if (chordMatches(chord, { ...press, inText: true }, mac)) return c.id;
  }
  return undefined;
}

/** A chord as a person reads it on this platform: `Mod+K` becomes `⌘ K` or `Ctrl K`. */
export function displayChord(chord: string, mac: boolean): string[] {
  const names: Record<string, string> = { ArrowDown: '↓', ArrowUp: '↑', ArrowLeft: '←', ArrowRight: '→', Escape: 'Esc', Enter: 'Enter' };
  return chord.split('+').map((p) => (p === 'Mod' ? (mac ? '⌘' : 'Ctrl') : (names[p] ?? p)));
}
