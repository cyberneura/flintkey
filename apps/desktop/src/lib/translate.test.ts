import { describe, expect, it } from 'vitest';
import { direction, guessSource, isModifierKey, isTranslateKey, modifierLabel, type Language } from './translate';

const jaEn: [Language, Language] = [
  { code: 'ja', name: 'Japanese' },
  { code: 'en', name: 'English' },
];

const key = (overrides: Partial<Parameters<typeof isTranslateKey>[0]>) => ({
  key: 'Enter',
  keyCode: 13,
  isComposing: false,
  altKey: false,
  ctrlKey: false,
  shiftKey: false,
  metaKey: false,
  ...overrides,
});

describe('isTranslateKey', () => {
  it('is Enter with the modifier alone', () => {
    expect(isTranslateKey(key({ altKey: true }), 'alt')).toBe(true);
    expect(isTranslateKey(key({ metaKey: true }), 'meta')).toBe(true);
    expect(isTranslateKey(key({}), 'alt')).toBe(false);
    expect(isTranslateKey(key({ altKey: true, shiftKey: true }), 'alt')).toBe(false);
    expect(isTranslateKey(key({ key: 'a', altKey: true }), 'alt')).toBe(false);
  });

  it('ignores the Enter that commits IME composition', () => {
    expect(isTranslateKey(key({ altKey: true, isComposing: true }), 'alt')).toBe(false);
    expect(isTranslateKey(key({ altKey: true, keyCode: 229 }), 'alt')).toBe(false);
  });

  it('still recognizes a held-down repeat, so it is consumed rather than run', () => {
    const repeated = { ...key({ altKey: true }), repeat: true };
    expect(isTranslateKey(repeated, 'alt')).toBe(true);
  });
});

describe('isModifierKey and modifierLabel', () => {
  it('names the keys', () => {
    expect(isModifierKey('Alt', 'alt')).toBe(true);
    expect(isModifierKey('Meta', 'alt')).toBe(false);
    expect(modifierLabel('alt', true)).toBe('⌥');
    expect(modifierLabel('ctrl', false)).toBe('Ctrl+');
  });
});

describe('guessSource and direction', () => {
  it('guesses from the letters used', () => {
    expect(guessSource('こんにちは', jaEn)).toBe(0);
    expect(guessSource('漢字', jaEn)).toBe(0);
    expect(guessSource('good morning', jaEn)).toBe(1);
    expect(guessSource('1234', jaEn)).toBe(null);
    expect(guessSource('안녕', jaEn)).toBe(null);
  });

  it('cannot tell two Latin languages apart', () => {
    const enFr: [Language, Language] = [
      { code: 'en', name: 'English' },
      { code: 'fr', name: 'French' },
    ];
    expect(guessSource('bonjour', enFr)).toBe(null);
    expect(direction('bonjour', enFr)).toBe('English ⇄ French');
  });

  it('shows the direction', () => {
    expect(direction('おはよう', jaEn)).toBe('Japanese → English');
    expect(direction('hello', jaEn)).toBe('English → Japanese');
    expect(direction('42', jaEn)).toBe('Japanese ⇄ English');
  });
});
