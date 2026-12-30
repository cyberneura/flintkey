import { intentFor, isImeKey, moveSelection, type KeyInput } from './keys';

// `AltGraph` is the right Alt on layouts that use it for typing characters (Windows).
const MODIFIER_KEYS = new Set(['Shift', 'Control', 'Alt', 'AltGraph', 'Meta', 'CapsLock', 'Fn', 'Super', 'Hyper']);

/**
 * Whether the key opens (and closes) the menu of the selected row: ⌘K on macOS, Ctrl+K elsewhere. On macOS Ctrl+K stays
 * the text field's own (delete to the end). Not during IME composition.
 */
export function isMenuShortcut(input: KeyInput & { altKey?: boolean }, mac: boolean): boolean {
  if (isImeKey(input) || input.shiftKey || input.altKey || input.key.toLowerCase() !== 'k') {
    return false;
  }
  return mac ? input.metaKey === true && !input.ctrlKey : input.ctrlKey && !input.metaKey;
}

/** What a key does while a row's menu is open. */
export type MenuKey =
  | { kind: 'move'; active: number }
  | { kind: 'choose'; index: number }
  | { kind: 'close' }
  /** A modifier key on its own: it may start Ctrl+N or Shift+Tab, so the menu stays. */
  | { kind: 'ignore' }
  /** The menu closes and the key does what it does in the launcher. */
  | { kind: 'pass' };

/**
 * The launcher's keys, applied to a menu of `count` items whose highlighted item is `active` (-1 for none): they
 * move in it, plain Enter chooses the highlighted item or the first (what Enter does on the row) when none is, and Esc closes only the
 * menu. Enter with modifier keys passes, as it may be a quick feature's keys.
 */
export function menuKey(
  input: KeyInput & { altKey?: boolean; getModifierState?: (key: string) => boolean },
  active: number,
  count: number,
): MenuKey {
  if (MODIFIER_KEYS.has(input.key)) {
    return { kind: 'ignore' };
  }
  const intent = intentFor(input);
  if (intent === 'next' || intent === 'previous') {
    const from = active < 0 && intent === 'previous' ? 0 : active;
    return { kind: 'move', active: moveSelection(from, count, intent === 'next' ? 1 : -1) };
  }
  // Chromium on Windows reports a held AltGr only as a modifier state, not as Ctrl + Alt.
  const modified =
    input.ctrlKey || input.shiftKey || input.metaKey || input.altKey || input.getModifierState?.('AltGraph');
  if (intent === 'run' && !modified) {
    return { kind: 'choose', index: Math.max(active, 0) };
  }
  if (intent === 'hide') {
    return { kind: 'close' };
  }
  return { kind: 'pass' };
}

/**
 * Where to draw a menu of `width` × `height` opened at the pointer (`x`, `y`) in a view of `viewWidth` ×
 * `viewHeight`: at the pointer, or on its other side when it would not fit, and never past the view's edges (the
 * window does not grow for it). `above` is where its bottom goes when it opens upwards, if not at `y`: a menu opened
 * under a row must not cover the row.
 */
export function placeMenu(
  x: number,
  y: number,
  width: number,
  height: number,
  viewWidth: number,
  viewHeight: number,
  above: number = y,
): { left: number; top: number } {
  const margin = 4;
  const left = x + width + margin <= viewWidth ? x : x - width;
  const top = y + height + margin <= viewHeight ? y : above - height;
  return {
    left: Math.max(margin, Math.min(left, viewWidth - width - margin)),
    top: Math.max(margin, Math.min(top, viewHeight - height - margin)),
  };
}
