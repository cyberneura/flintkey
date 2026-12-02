/** Quick translation in the launcher: the key that starts it, and the direction shown before it is asked for. */

import { isModifierEnter, type Modifier } from './modifier';

export { isModifierKey, modifierLabel, type KeyState, type Modifier } from './modifier';

/** Enter with the quick translation modifier (see [`isModifierEnter`]). */
export const isTranslateKey = isModifierEnter;

export interface Language {
  /** As written in `settings.yaml`: a code such as `ja`, or a name. */
  code: string;
  /** For showing: `Japanese`. */
  name: string;
}

/** `quick_translate` from the settings, as the app hands it to the page. */
export interface TranslateSettings {
  modifier: Modifier;
  languages: [Language, Language];
  /** Whether this OS can read a translation aloud. */
  speak: boolean;
}

/** What the model answers (`translate::Translation` in the core). */
export interface Translation {
  source_language: string;
  target_language: string;
  translation: string;
  pronunciation: string | null;
}

const SCRIPTS: [RegExp, string[]][] = [
  [/[\p{Script=Hiragana}\p{Script=Katakana}]/u, ['ja']],
  [/\p{Script=Hangul}/u, ['ko']],
  [/\p{Script=Han}/u, ['ja', 'zh']],
  [/\p{Script=Thai}/u, ['th']],
  [/\p{Script=Cyrillic}/u, ['ru']],
];
/** Languages not written in the Latin alphabet, among the codes the app names. */
const NON_LATIN = new Set(['ja', 'zh', 'ko', 'th', 'ru']);

/**
 * A guess at the index (0 or 1) of the language the text is in, from the letters it uses; `null` when it cannot
 * tell. Only for the hint: the model detects the language itself.
 */
export function guessSource(text: string, languages: [Language, Language]): number | null {
  const codes = languages.map((language) => language.code.toLowerCase());
  for (const [script, candidates] of SCRIPTS) {
    if (script.test(text)) {
      const found = codes.findIndex((code) => candidates.includes(code));
      return found === -1 ? null : found;
    }
  }
  if (/\p{Script=Latin}/u.test(text)) {
    const latin = codes.map((code) => !NON_LATIN.has(code));
    // Only when exactly one of the two is written in Latin letters.
    if (latin[0] !== latin[1]) return latin[0] ? 0 : 1;
  }
  return null;
}

/**
 * The hint for the direction: `Japanese → English` when the source can be guessed, `Japanese ⇄ English` otherwise.
 * A text in neither language goes into the first (as the model is told).
 */
export function direction(text: string, languages: [Language, Language]): string {
  const [first, second] = languages;
  const source = guessSource(text, languages);
  if (source === null) return `${first.name} ⇄ ${second.name}`;
  return source === 0 ? `${first.name} → ${second.name}` : `${second.name} → ${first.name}`;
}
