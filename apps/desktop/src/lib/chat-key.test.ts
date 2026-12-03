import { describe, expect, it } from 'vitest';
import { chatHint } from './chat-key';
import { noModifiers } from './modifier';

describe('chatHint', () => {
  it('names the keys and the AI', () => {
    expect(chatHint({ modifier: { ...noModifiers(), meta: 'either' }, provider: 'Claude Code' }, true)).toBe(
      '⌘↵ Quick chat (Claude Code)',
    );
    expect(chatHint({ modifier: { ...noModifiers(), ctrl: 'either' }, provider: 'Codex' }, false)).toBe(
      'Ctrl+↵ Quick chat (Codex)',
    );
    expect(
      chatHint({ modifier: { ...noModifiers(), shift: 'either', meta: 'right' }, provider: 'Codex' }, true),
    ).toBe('⇧ right ⌘↵ Quick chat (Codex)');
  });
});
