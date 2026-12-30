import type { Modifiers } from './modifier';
import { completion, type Param } from './params';

/** What the menu needs to know about a row. */
export interface MenuRow {
  kind: string;
  keywords: string[];
  params: Param[];
  editable: boolean;
  /** Set for an installed app found on this machine. `path` is `null` when Windows only gives an id for it. */
  app: { path: string | null } | null;
  /** Whether it is a command file's URL. */
  url: boolean;
}

/** A place the typed text can be sent to (`send_to` in the settings). */
export interface Destination {
  /** The id `run` takes. */
  id: string;
  title: string;
  /** The keys that send to it with Enter, if it has any. */
  modifier: Modifiers | null;
}

export type RowAction =
  | { kind: 'run' }
  | { kind: 'edit' }
  | { kind: 'copy-url' }
  | { kind: 'reveal' }
  | { kind: 'copy-path'; path: string }
  | { kind: 'new-app-command' }
  | { kind: 'send'; to: Destination };

export interface RowMenuItem {
  label: string;
  action: RowAction;
}

/** What Enter does on the row, by its kind. */
function runLabel(row: MenuRow): string {
  if (row.app) return 'Open';
  if (row.kind === 'calc') return 'Copy Answer';
  return row.kind === 'send' ? 'Send' : 'Run';
}

/** What can be done with a row, the default first, then where what is typed can be sent. */
export function rowMenu(
  row: MenuRow,
  query: string,
  destinations: Destination[],
  mac: boolean,
): { row: RowMenuItem[]; send: RowMenuItem[] } {
  const items: RowMenuItem[] = [{ label: runLabel(row), action: { kind: 'run' } }];
  if (row.app) {
    if (row.app.path !== null) {
      items.push(
        { label: mac ? 'Show in Finder' : 'Show in Explorer', action: { kind: 'reveal' } },
        { label: 'Copy Path', action: { kind: 'copy-path', path: row.app.path } },
      );
    }
    items.push({ label: 'Add Command for This App…', action: { kind: 'new-app-command' } });
  }
  // The URL that would open. Until a required value is typed there is none.
  if (row.url && completion(row.keywords, row.params, query) === null) {
    items.push({ label: 'Copy URL', action: { kind: 'copy-url' } });
  }
  if (row.editable) items.push({ label: 'Edit Command…', action: { kind: 'edit' } });
  // A destination's row is there because the list is already the destinations.
  const offered = query.trim() === '' || row.kind === 'send' ? [] : destinations;
  return { row: items, send: offered.map((to) => ({ label: to.title, action: { kind: 'send', to } })) };
}
