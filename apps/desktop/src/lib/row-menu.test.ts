import { describe, expect, it } from 'vitest';
import { rowMenu, type Destination, type MenuRow } from './row-menu';

const row = (overrides: Partial<MenuRow> = {}): MenuRow => ({
  kind: 'script',
  keywords: [],
  params: [],
  editable: true,
  app: null,
  url: false,
  ...overrides,
});
const app = (path: string | null) => row({ kind: 'app', editable: false, app: { path } });
const google: Destination = { id: 'send:0', title: 'Search Google', modifier: null };
const labels = (...args: Parameters<typeof rowMenu>) => rowMenu(...args).row.map((item) => item.label);

describe('rowMenu', () => {
  it('offers running and editing a command file', () => {
    expect(labels(row(), '', [], true)).toEqual(['Run', 'Edit Command…']);
  });

  it('offers what can be done with an installed app', () => {
    expect(labels(app('/Applications/Safari.app'), '', [], true)).toEqual([
      'Open',
      'Show in Finder',
      'Copy Path',
      'Add Command for This App…',
    ]);
    expect(labels(app('C:\\Tools\\tool.exe'), '', [], false)).toContain('Show in Explorer');
  });

  it('leaves out what needs the path of an app Windows only gives an id for', () => {
    expect(labels(app(null), '', [], false)).toEqual(['Open', 'Add Command for This App…']);
  });

  it('copies a URL once its required values are typed', () => {
    // Arrange
    const plain = row({ kind: 'url', url: true });
    const repo = row({ kind: 'url', url: true, keywords: ['gh'], params: [{ name: 'repo', required: true }] });

    // Act / Assert
    expect(labels(plain, '', [], true)).toEqual(['Run', 'Copy URL', 'Edit Command…']);
    expect(labels(repo, 'gh', [], true)).toEqual(['Run', 'Edit Command…']);
    expect(labels(repo, 'gh flintkey', [], true)).toEqual(['Run', 'Copy URL', 'Edit Command…']);
  });

  it('offers where the typed text can be sent, whatever the row', () => {
    // Arrange
    const send = (kind: string, query: string) =>
      rowMenu(row({ kind }), query, [google], true).send.map((item) => item.action);

    // Act / Assert
    expect(send('script', 'git')).toEqual([{ kind: 'send', to: google }]);
    expect(send('script', '  ')).toEqual([]);
    // The list is the destinations already.
    expect(send('send', 'nothing like it')).toEqual([]);
  });

  it('names what Enter does on rows without a file', () => {
    expect(labels(row({ kind: 'calc', editable: false }), '1+1', [], true)).toEqual(['Copy Answer']);
    expect(labels(row({ kind: 'send', editable: false }), 'x', [], true)).toEqual(['Send']);
    expect(labels(row({ kind: 'flintkey', editable: false }), 'x', [], true)).toEqual(['Run']);
  });
});
