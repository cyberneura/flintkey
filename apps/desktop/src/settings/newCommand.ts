import type { CommandForm } from './api';

/**
 * The fields a new command starts with, from what was typed after "Add New Command…" in the launcher: a web
 * address becomes the URL to open, anything else the title.
 */
export function newCommandFields(typed: string): Partial<CommandForm> {
  const text = typed.trim();
  if (text === '') return {};
  if (/^https?:\/\/\S+$/i.test(text)) return { kind: 'url', url: text };
  return { title: text };
}
