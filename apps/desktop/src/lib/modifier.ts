/**
 * The modifier keys held with Enter in the launcher (quick translation, quick chat): one or more keys, each of
 * which may have to be the left or the right one of its pair. The core's `modifier.rs` reads and writes the same
 * text (`shift+right-meta`).
 */

import { isImeKey } from './keys';

export type Key = 'ctrl' | 'alt' | 'shift' | 'meta';
export type Side = 'either' | 'left' | 'right';
/** The keys to hold. `null`: the key must not be held. */
export type Modifiers = Record<Key, Side | null>;

/** In the order they are written. */
export const KEYS: readonly Key[] = ['ctrl', 'alt', 'shift', 'meta'];

export interface Flags {
  altKey: boolean;
  ctrlKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
}

export interface KeyState extends Flags {
  key: string;
  keyCode: number;
  isComposing: boolean;
}

/** Which key of each pair is down, as far as the window saw it go down. */
export type Held = Record<Key, { left: boolean; right: boolean }>;

export const noModifiers = (): Modifiers => ({ ctrl: null, alt: null, shift: null, meta: null });

export const noneHeld = (): Held => ({
  ctrl: { left: false, right: false },
  alt: { left: false, right: false },
  shift: { left: false, right: false },
  meta: { left: false, right: false },
});

export const noFlags = (): Flags => ({ altKey: false, ctrlKey: false, shiftKey: false, metaKey: false });

/** `KeyboardEvent.code` of each modifier key. `OS…` is what some engines call the Windows key. */
const CODES: Record<string, [Key, 'left' | 'right']> = {
  ControlLeft: ['ctrl', 'left'],
  ControlRight: ['ctrl', 'right'],
  AltLeft: ['alt', 'left'],
  AltRight: ['alt', 'right'],
  ShiftLeft: ['shift', 'left'],
  ShiftRight: ['shift', 'right'],
  MetaLeft: ['meta', 'left'],
  MetaRight: ['meta', 'right'],
  OSLeft: ['meta', 'left'],
  OSRight: ['meta', 'right'],
};

function flag(flags: Flags, key: Key): boolean {
  return { ctrl: flags.ctrlKey, alt: flags.altKey, shift: flags.shiftKey, meta: flags.metaKey }[key];
}

/**
 * `held` after a key went down or up. An Enter press only says that Option is down, not which one, so the sides
 * are followed from the modifier keys' own events. A key whose release the window missed (it lost the focus
 * meanwhile) is dropped as soon as an event says that modifier is no longer down.
 */
export function track(held: Held, event: Flags & { type: string; code: string }): Held {
  const next = noneHeld();
  for (const key of KEYS) next[key] = { ...held[key] };
  const pressed = CODES[event.code];
  if (pressed) next[pressed[0]][pressed[1]] = event.type === 'keydown';
  for (const key of KEYS) {
    if (!flag(event, key)) next[key] = { left: false, right: false };
  }
  return next;
}

/** `yes`: these are the keys. `side`: the right keys, but not (known to be) on the side asked for. */
export type Fit = 'yes' | 'side' | 'no';

/** How the modifier keys down now fit `modifiers`: exactly its keys and no other, each on the side it names. */
export function fit(modifiers: Modifiers, flags: Flags, held: Held): Fit {
  if (KEYS.some((key) => (modifiers[key] !== null) !== flag(flags, key))) return 'no';
  // Not one of the keys at all: nothing to hold.
  if (KEYS.every((key) => modifiers[key] === null)) return 'no';
  for (const key of KEYS) {
    const side = modifiers[key];
    if (side === 'left' && !(held[key].left && !held[key].right)) return 'side';
    if (side === 'right' && !(held[key].right && !held[key].left)) return 'side';
  }
  return 'yes';
}

/**
 * How a key press fits Enter with `modifiers`, outside IME composition. WebKit sends the Enter that commits
 * composition with `isComposing: false`, so keyCode is checked too. A held-down repeat fits as well: the caller
 * consumes it without acting again, so it never reaches the plain Enter.
 */
export function enterFit(input: KeyState, modifiers: Modifiers, held: Held): Fit {
  if (input.key !== 'Enter' || isImeKey(input)) return 'no';
  return fit(modifiers, input, held);
}

const MAC_SYMBOLS: Record<Key, string> = { ctrl: '⌃', alt: '⌥', shift: '⇧', meta: '⌘' };
const NAMES: Record<Key, string> = { ctrl: 'Ctrl', alt: 'Alt', shift: 'Shift', meta: 'Win' };

/** How the keys are written before `↵` in a hint: `⇧⌘`, `right ⌥`, `Ctrl+Shift+`, `Right Alt+`. */
export function modifierLabel(modifiers: Modifiers, mac: boolean): string {
  const used = KEYS.filter((key) => modifiers[key] !== null);
  if (mac) {
    const sided = used.some((key) => modifiers[key] !== 'either');
    return used
      .map((key) => (modifiers[key] === 'either' ? MAC_SYMBOLS[key] : `${modifiers[key]} ${MAC_SYMBOLS[key]}`))
      .join(sided ? ' ' : '');
  }
  return used
    .map((key) => {
      const side = modifiers[key];
      return `${side === 'either' ? '' : side === 'left' ? 'Left ' : 'Right '}${NAMES[key]}+`;
    })
    .join('');
}

const ALIASES: Record<string, Key> = {
  ctrl: 'ctrl',
  control: 'ctrl',
  alt: 'alt',
  option: 'alt',
  opt: 'alt',
  shift: 'shift',
  meta: 'meta',
  cmd: 'meta',
  command: 'meta',
  super: 'meta',
  win: 'meta',
};

/** Reads `shift+right-meta` as the core does. `null` when it is not a combination of modifier keys. */
export function parseModifiers(text: string): Modifiers | null {
  if (text.trim() === '') return null;
  const modifiers = noModifiers();
  for (const part of text.split('+')) {
    const lower = part.trim().toLowerCase();
    const side: Side = lower.startsWith('left-') ? 'left' : lower.startsWith('right-') ? 'right' : 'either';
    const key = ALIASES[side === 'either' ? lower : lower.slice(side.length + 1)];
    if (!key || modifiers[key] !== null) return null;
    modifiers[key] = side;
  }
  return modifiers;
}

/** As written in `settings.yaml`: `shift+right-meta`. Empty when no key is chosen. */
export function formatModifiers(modifiers: Modifiers): string {
  return KEYS.filter((key) => modifiers[key] !== null)
    .map((key) => (modifiers[key] === 'either' ? key : `${modifiers[key]}-${key}`))
    .join('+');
}

/**
 * Whether some way of holding the keys starts both: the same keys, and no key that one wants on the left and the
 * other on the right. `alt` and `right-alt` overlap; `left-alt` and `right-alt`, or `alt` and `alt+shift`, do not.
 */
export function overlaps(one: Modifiers, other: Modifiers): boolean {
  return KEYS.every((key) => {
    const [mine, theirs] = [one[key], other[key]];
    if (mine === null || theirs === null) return mine === theirs;
    return mine === 'either' || theirs === 'either' || mine === theirs;
  });
}
