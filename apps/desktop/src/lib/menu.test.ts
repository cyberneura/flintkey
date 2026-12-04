import { describe, expect, it } from 'vitest';
import { menuKey, placeMenu } from './menu';

describe('placeMenu', () => {
  it('opens at the pointer when the menu fits there', () => {
    // Arrange / Act
    const placed = placeMenu(100, 50, 160, 60, 720, 480);

    // Assert
    expect(placed).toEqual({ left: 100, top: 50 });
  });

  it('opens left of the pointer near the right edge', () => {
    // Arrange / Act
    const placed = placeMenu(650, 50, 160, 60, 720, 480);

    // Assert
    expect(placed).toEqual({ left: 490, top: 50 });
  });

  it('opens above the pointer near the bottom edge', () => {
    // Arrange / Act
    const placed = placeMenu(100, 450, 160, 60, 720, 480);

    // Assert
    expect(placed).toEqual({ left: 100, top: 390 });
  });

  it('stays inside a view too small for either side', () => {
    // Arrange / Act
    const placed = placeMenu(100, 40, 160, 60, 200, 80);

    // Assert
    expect(placed).toEqual({ left: 4, top: 4 });
  });
});

describe('menuKey', () => {
  function key(name: string, overrides: Partial<Parameters<typeof menuKey>[0]> = {}) {
    return { key: name, keyCode: 0, isComposing: false, ctrlKey: false, shiftKey: false, ...overrides };
  }

  it.each([
    ['ArrowDown', {}, -1, 0],
    ['ArrowUp', {}, -1, 1],
    ['ArrowDown', {}, 1, 0],
    ['Tab', { shiftKey: true }, 0, 1],
    ['n', { ctrlKey: true }, 0, 1],
  ] as const)('%s %o from %i highlights %i', (name, overrides, active, expected) => {
    // Arrange / Act
    const found = menuKey(key(name, overrides), active, 2);

    // Assert
    expect(found).toEqual({ kind: 'move', active: expected });
  });

  it('chooses the highlighted item with Enter, or the first when none is highlighted', () => {
    // Arrange / Act
    const highlighted = menuKey(key('Enter'), 1, 2);
    const none = menuKey(key('Enter'), -1, 2);

    // Assert
    expect(highlighted).toEqual({ kind: 'choose', index: 1 });
    expect(none).toEqual({ kind: 'choose', index: 0 });
  });

  it.each([{ ctrlKey: true }, { shiftKey: true }, { metaKey: true }, { altKey: true }])(
    'passes Enter with %o, which may be a quick feature',
    (overrides) => {
      expect(menuKey(key('Enter', overrides), 1, 2)).toEqual({ kind: 'pass' });
    },
  );

  it.each(['Shift', 'Control', 'Alt', 'AltGraph', 'Meta'])('keeps the menu for %s pressed on its own', (name) => {
    expect(menuKey(key(name), 0, 2)).toEqual({ kind: 'ignore' });
  });

  it('passes Enter with AltGr held, which Windows reports only as a modifier state', () => {
    // Arrange
    const input = key('Enter', { getModifierState: (name: string) => name === 'AltGraph' });

    // Act / Assert
    expect(menuKey(input, 0, 2)).toEqual({ kind: 'pass' });
  });

  it('closes only the menu with Esc', () => {
    expect(menuKey(key('Escape'), 0, 2)).toEqual({ kind: 'close' });
  });

  it.each([
    ['a', {}],
    [',', { metaKey: true }],
    ['Enter', { isComposing: true, keyCode: 229 }],
  ] as const)('passes %s %o to the launcher', (name, overrides) => {
    expect(menuKey(key(name, overrides), 0, 2)).toEqual({ kind: 'pass' });
  });
});
