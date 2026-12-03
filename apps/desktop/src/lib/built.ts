/** The build time, as the About pane shows it. */

function pad(value: number): string {
  return String(value).padStart(2, '0');
}

/**
 * The WebView's short name for the local time zone at `date`. It is an abbreviation only where the display language
 * has one (`PST` in US English); elsewhere it is an offset (`GMT+9`).
 */
export function zoneName(date: Date): string {
  const parts = new Intl.DateTimeFormat(undefined, { timeZoneName: 'short' }).formatToParts(date);
  return parts.find((part) => part.type === 'timeZoneName')?.value ?? '';
}

/**
 * `(2026-12-03 10:20 JST)`: `date` in this machine's time zone, to the minute. `zone` is the abbreviation the app
 * got from the OS; where it got none, the WebView's name for the zone stands in.
 */
export function builtLine(date: Date, zone: string | null): string {
  const day = `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
  const time = `${pad(date.getHours())}:${pad(date.getMinutes())}`;
  return `(${[day, time, zone || zoneName(date)].filter((part) => part !== '').join(' ')})`;
}
