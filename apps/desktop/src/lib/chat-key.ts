/** Quick chat in the launcher: the key that starts it, and its hint. */

import { isModifierEnter, modifierLabel, type Modifier } from './modifier';

/** `quick_chat` from the settings, as the app hands it to the launcher. */
export interface ChatSettings {
  modifier: Modifier;
  /** The name of the CLI (`Claude Code`). */
  provider: string;
}

/** Enter with the quick chat modifier (see [`isModifierEnter`]). */
export const isChatKey = isModifierEnter;

/** The hint shown while the modifier is held over typed text: `⌘↵ Quick chat (Claude Code)`. */
export function chatHint(settings: ChatSettings, mac: boolean): string {
  return `${modifierLabel(settings.modifier, mac)}↵ Quick chat (${settings.provider})`;
}
