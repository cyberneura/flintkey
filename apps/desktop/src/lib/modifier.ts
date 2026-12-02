/** Modifier keys held with Enter in the launcher (quick translation, quick chat). */

import { isImeKey } from './keys';

export type Modifier = 'alt' | 'ctrl' | 'shift' | 'meta';

export interface KeyState {
  key: string;
  keyCode: number;
  isComposing: boolean;
  altKey: boolean;
  ctrlKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
}

/** `KeyboardEvent.key` of each modifier. */
const KEY_NAMES: Record<Modifier, string> = { alt: 'Alt', ctrl: 'Control', shift: 'Shift', meta: 'Meta' };

function held(input: KeyState, modifier: Modifier): boolean {
  return { alt: input.altKey, ctrl: input.ctrlKey, shift: input.shiftKey, meta: input.metaKey }[modifier];
}

/** Whether the key is the modifier itself (to show the hint while it is held). */
export function isModifierKey(key: string, modifier: Modifier): boolean {
  return key === KEY_NAMES[modifier];
}

/**
 * Whether the key press is Enter with the modifier (and no other modifier), outside IME composition. WebKit sends
 * the Enter that commits composition with `isComposing: false`, so keyCode is checked too. Also true for a
 * held-down repeat: the caller consumes it without acting again, so it never reaches the plain Enter.
 */
export function isModifierEnter(input: KeyState, modifier: Modifier): boolean {
  if (input.key !== 'Enter' || isImeKey(input)) {
    return false;
  }
  const others = (['alt', 'ctrl', 'shift', 'meta'] as Modifier[]).filter((other) => other !== modifier);
  return held(input, modifier) && others.every((other) => !held(input, other));
}

/** How the modifier is written in the hint. */
export function modifierLabel(modifier: Modifier, mac: boolean): string {
  if (mac) return { alt: '⌥', ctrl: '⌃', shift: '⇧', meta: '⌘' }[modifier];
  return { alt: 'Alt+', ctrl: 'Ctrl+', shift: 'Shift+', meta: 'Win+' }[modifier];
}
