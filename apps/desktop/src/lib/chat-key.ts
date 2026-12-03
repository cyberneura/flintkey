/** Quick chat in the launcher: its settings and its hint. */

import { modifierLabel, type Modifiers } from './modifier';

/** `quick_chat` from the settings, as the app hands it to the launcher. */
export interface ChatSettings {
  /** The keys held with Enter to start a chat. */
  modifier: Modifiers;
  /** The name of the AI (`Claude Code`). */
  provider: string;
}

/** The hint shown while the modifier is held over typed text: `⌘↵ Quick chat (Claude Code)`. */
export function chatHint(settings: ChatSettings, mac: boolean): string {
  return `${modifierLabel(settings.modifier, mac)}↵ Quick chat (${settings.provider})`;
}
