import { describe, expect, it } from 'vitest';
import {
  enterFit,
  fit,
  formatModifiers,
  modifierLabel,
  noFlags,
  noModifiers,
  noneHeld,
  overlaps,
  parseModifiers,
  track,
  type Flags,
  type Held,
  type Modifiers,
} from './modifier';

const modifiers = (text: string): Modifiers => {
  const parsed = parseModifiers(text);
  if (!parsed) throw new Error(`not modifiers: ${text}`);
  return parsed;
};

const flags = (overrides: Partial<Flags> = {}): Flags => ({ ...noFlags(), ...overrides });

const enter = (overrides: Partial<Flags & { key: string; keyCode: number; isComposing: boolean }> = {}) => ({
  key: 'Enter',
  keyCode: 13,
  isComposing: false,
  ...noFlags(),
  ...overrides,
});

/** The sides after the given key events, each `[type, code, flags after it]`. */
const after = (...events: [string, string, Partial<Flags>][]): Held =>
  events.reduce((held, [type, code, now]) => track(held, { type, code, ...flags(now) }), noneHeld());

describe('parseModifiers and formatModifiers', () => {
  it('reads one key, several keys and sides, with the names the core takes', () => {
    expect(parseModifiers('alt')).toEqual({ ...noModifiers(), alt: 'either' });
    expect(parseModifiers(' Shift + right-CMD+left-option ')).toEqual({
      ctrl: null,
      alt: 'left',
      shift: 'either',
      meta: 'right',
    });
    expect(parseModifiers('control')).toEqual({ ...noModifiers(), ctrl: 'either' });
  });

  it('refuses what is not a combination of modifier keys', () => {
    for (const text of ['', ' ', 'fn', 'alt+', 'middle-alt', 'left-', 'alt+option', 'left-meta+right-cmd']) {
      expect(parseModifiers(text), text).toBeNull();
    }
  });

  it('writes the keys in a fixed order, and what it writes reads back the same', () => {
    for (const text of ['alt', 'ctrl+alt+shift+meta', 'right-alt', 'ctrl+left-shift', 'left-ctrl+right-meta']) {
      expect(formatModifiers(modifiers(text))).toBe(text);
    }
    expect(formatModifiers(modifiers('cmd+shift'))).toBe('shift+meta');
    expect(formatModifiers(noModifiers())).toBe('');
  });
});

describe('overlaps', () => {
  it('is true when one way of holding the keys starts both', () => {
    const overlapping = [
      ['alt', 'alt'],
      ['alt', 'right-alt'],
      ['left-alt', 'option'],
      ['shift+meta', 'cmd+left-shift'],
    ];
    const apart = [
      ['alt', 'meta'],
      ['left-alt', 'right-alt'],
      ['alt', 'alt+shift'],
      ['shift+left-meta', 'shift+right-meta'],
    ];
    for (const [one, other] of overlapping) {
      expect(overlaps(modifiers(one), modifiers(other)), `${one} / ${other}`).toBe(true);
      expect(overlaps(modifiers(other), modifiers(one)), `${other} / ${one}`).toBe(true);
    }
    for (const [one, other] of apart) {
      expect(overlaps(modifiers(one), modifiers(other)), `${one} / ${other}`).toBe(false);
      expect(overlaps(modifiers(other), modifiers(one)), `${other} / ${one}`).toBe(false);
    }
  });
});

describe('track', () => {
  it('follows which key of a pair went down and up', () => {
    const rightDown = after(['keydown', 'AltRight', { altKey: true }]);
    const bothDown = track(rightDown, { type: 'keydown', code: 'AltLeft', ...flags({ altKey: true }) });
    const leftOnly = track(bothDown, { type: 'keyup', code: 'AltRight', ...flags({ altKey: true }) });
    const none = track(leftOnly, { type: 'keyup', code: 'AltLeft', ...flags() });

    expect(rightDown.alt).toEqual({ left: false, right: true });
    expect(bothDown.alt).toEqual({ left: true, right: true });
    expect(leftOnly.alt).toEqual({ left: true, right: false });
    expect(none).toEqual(noneHeld());
  });

  it('does not change the sides it was given', () => {
    const before = noneHeld();

    track(before, { type: 'keydown', code: 'MetaLeft', ...flags({ metaKey: true }) });

    expect(before).toEqual(noneHeld());
  });

  it('drops a key whose release the window missed, as soon as an event says it is up', () => {
    // The window lost the focus with right Option down, and never saw it released.
    const stale = after(['keydown', 'AltRight', { altKey: true }]);

    const later = track(stale, { type: 'keydown', code: 'KeyA', ...flags() });

    expect(later.alt).toEqual({ left: false, right: false });
  });

  it('reads the Windows key under either of its codes', () => {
    expect(after(['keydown', 'OSRight', { metaKey: true }]).meta).toEqual({ left: false, right: true });
    expect(after(['keydown', 'MetaLeft', { metaKey: true }]).meta).toEqual({ left: true, right: false });
  });
});

describe('fit', () => {
  it('wants exactly the keys named, whichever side when none is named', () => {
    const alt = modifiers('alt');
    expect(fit(alt, flags({ altKey: true }), noneHeld())).toBe('yes');
    expect(fit(alt, flags({ altKey: true }), after(['keydown', 'AltRight', { altKey: true }]))).toBe('yes');
    expect(fit(alt, flags({ altKey: true, shiftKey: true }), noneHeld())).toBe('no');
    expect(fit(alt, flags({ metaKey: true }), noneHeld())).toBe('no');
    expect(fit(alt, flags(), noneHeld())).toBe('no');
  });

  it('takes several keys together', () => {
    const combination = modifiers('shift+meta');
    expect(fit(combination, flags({ shiftKey: true, metaKey: true }), noneHeld())).toBe('yes');
    expect(fit(combination, flags({ metaKey: true }), noneHeld())).toBe('no');
    expect(fit(combination, flags({ shiftKey: true, metaKey: true, altKey: true }), noneHeld())).toBe('no');
  });

  it('tells the side apart, and does not guess a side it did not see', () => {
    const right = modifiers('right-alt');
    const down = flags({ altKey: true });
    const rightHeld = after(['keydown', 'AltRight', { altKey: true }]);
    const leftHeld = after(['keydown', 'AltLeft', { altKey: true }]);
    const bothHeld = after(['keydown', 'AltRight', { altKey: true }], ['keydown', 'AltLeft', { altKey: true }]);

    expect(fit(right, down, rightHeld)).toBe('yes');
    expect(fit(right, down, leftHeld)).toBe('side');
    expect(fit(right, down, bothHeld)).toBe('side');
    // Pressed before the window had the keyboard: the side is not known.
    expect(fit(right, down, noneHeld())).toBe('side');
    expect(fit(modifiers('left-alt'), down, leftHeld)).toBe('yes');
  });

  it('never fits a combination with no key (plain Enter stays plain)', () => {
    expect(fit(noModifiers(), flags(), noneHeld())).toBe('no');
  });
});

describe('enterFit', () => {
  it('is Enter with the keys alone', () => {
    expect(enterFit(enter({ altKey: true }), modifiers('alt'), noneHeld())).toBe('yes');
    expect(enterFit(enter({ metaKey: true }), modifiers('meta'), noneHeld())).toBe('yes');
    expect(enterFit(enter(), modifiers('alt'), noneHeld())).toBe('no');
    expect(enterFit(enter({ altKey: true, shiftKey: true }), modifiers('alt'), noneHeld())).toBe('no');
    expect(enterFit(enter({ key: 'a', altKey: true }), modifiers('alt'), noneHeld())).toBe('no');
  });

  it('is not the Enter that commits IME composition', () => {
    expect(enterFit(enter({ altKey: true, isComposing: true }), modifiers('alt'), noneHeld())).toBe('no');
    expect(enterFit(enter({ altKey: true, keyCode: 229 }), modifiers('alt'), noneHeld())).toBe('no');
  });

  it('still recognizes a held-down repeat, so it is consumed rather than run', () => {
    const repeated = { ...enter({ altKey: true }), repeat: true };
    expect(enterFit(repeated, modifiers('alt'), noneHeld())).toBe('yes');
  });

  it('reports Enter with the right keys on the wrong side, so it can be consumed', () => {
    const leftHeld = after(['keydown', 'MetaLeft', { metaKey: true }]);

    expect(enterFit(enter({ metaKey: true }), modifiers('right-meta'), leftHeld)).toBe('side');
  });
});

describe('modifierLabel', () => {
  it('writes symbols on macOS and names elsewhere', () => {
    expect(modifierLabel(modifiers('alt'), true)).toBe('⌥');
    expect(modifierLabel(modifiers('shift+meta'), true)).toBe('⇧⌘');
    expect(modifierLabel(modifiers('ctrl'), false)).toBe('Ctrl+');
    expect(modifierLabel(modifiers('ctrl+shift'), false)).toBe('Ctrl+Shift+');
  });

  it('names the side', () => {
    expect(modifierLabel(modifiers('right-alt'), true)).toBe('right ⌥');
    expect(modifierLabel(modifiers('shift+left-meta'), true)).toBe('⇧ left ⌘');
    expect(modifierLabel(modifiers('right-alt'), false)).toBe('Right Alt+');
    expect(modifierLabel(modifiers('ctrl+left-meta'), false)).toBe('Ctrl+Left Win+');
  });
});
