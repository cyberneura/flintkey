import { describe, expect, it } from 'vitest';
import { chatHint, isChatKey } from './chat-key';

const key = (overrides: Partial<Parameters<typeof isChatKey>[0]>) => ({
  key: 'Enter',
  keyCode: 13,
  isComposing: false,
  altKey: false,
  ctrlKey: false,
  shiftKey: false,
  metaKey: false,
  ...overrides,
});

describe('isChatKey', () => {
  it('is Enter with the modifier alone', () => {
    expect(isChatKey(key({ metaKey: true }), 'meta')).toBe(true);
    expect(isChatKey(key({ metaKey: true, altKey: true }), 'meta')).toBe(false);
    expect(isChatKey(key({ altKey: true }), 'meta')).toBe(false);
    expect(isChatKey(key({}), 'meta')).toBe(false);
  });

  it('ignores the Enter that commits IME composition', () => {
    expect(isChatKey(key({ metaKey: true, isComposing: true }), 'meta')).toBe(false);
    expect(isChatKey(key({ metaKey: true, keyCode: 229 }), 'meta')).toBe(false);
  });
});

describe('chatHint', () => {
  it('names the key and the CLI', () => {
    expect(chatHint({ modifier: 'meta', provider: 'Claude Code' }, true)).toBe('⌘↵ Quick chat (Claude Code)');
    expect(chatHint({ modifier: 'ctrl', provider: 'Codex' }, false)).toBe('Ctrl+↵ Quick chat (Codex)');
  });
});
