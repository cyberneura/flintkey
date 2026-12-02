/** Quick translation in the launcher: the key that starts it, and the direction shown before it is asked for. */

import { isImeKey } from './keys';

export type Modifier = 'alt' | 'ctrl' | 'shift' | 'meta';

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
 * held-down repeat: the caller consumes it without translating again, so it never reaches the plain Enter.
 */
export function isTranslateKey(input: KeyState, modifier: Modifier): boolean {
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
