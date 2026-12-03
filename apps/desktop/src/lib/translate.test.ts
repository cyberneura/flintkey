import { describe, expect, it } from 'vitest';
import { direction, guessSource, type Language } from './translate';

const jaEn: [Language, Language] = [
  { code: 'ja', name: 'Japanese' },
  { code: 'en', name: 'English' },
];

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
