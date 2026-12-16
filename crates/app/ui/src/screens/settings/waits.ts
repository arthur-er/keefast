// The waits General Settings offers for the idle lock and for clearing the clipboard, as the
// GPUI settings offered them.

/** Seconds; `null` is never. */
export type Wait = number | null;

export const IDLE_LOCK_WAITS: readonly Wait[] = [60, 5 * 60, 15 * 60, 30 * 60, 60 * 60, 4 * 60 * 60, null];
export const CLIPBOARD_WAITS: readonly Wait[] = [10, 20, 30, 60, 2 * 60, 5 * 60, null];

/** A wait in its largest whole unit: "30 s", "5 min", "1 h" or "Never". */
export function describeWait(seconds: Wait): string {
  if (seconds === null) return "Never";
  if (seconds >= 3600 && seconds % 3600 === 0) return `${seconds / 3600} h`;
  if (seconds >= 60 && seconds % 60 === 0) return `${seconds / 60} min`;
  return `${seconds} s`;
}

/** The waits to offer, with `chosen` among them in its place even when it isn't one of
 * `offered`, as when the config file was edited by hand. */
export function waitsWith(offered: readonly Wait[], chosen: Wait): Wait[] {
  if (offered.includes(chosen)) return [...offered];
  const waits = [...offered];
  const at = waits.findIndex((wait) => wait === null || (chosen !== null && wait > chosen));
  waits.splice(at < 0 ? waits.length : at, 0, chosen);
  return waits;
}

/** The longest wait the user can type: a day. */
export const MAX_WAIT = 24 * 60 * 60;

/** A wait the user typed, in seconds: "90 s", "10 min", "1.5 h", or a bare number in `unit`
 * seconds (60 for minutes). `null` when it isn't one, or isn't between 1 s and a day. */
export function parseWait(text: string, unit = 1): number | null {
  const match = /^\s*(\d+(?:[.,]\d+)?)\s*(s|secs?|seconds?|m|mins?|minutes?|h|hrs?|hours?)?\s*$/i.exec(text);
  if (!match) return null;
  const amount = Number(match[1]!.replace(",", "."));
  const word = match[2]?.toLowerCase();
  const scale = word === undefined ? unit : word.startsWith("h") ? 3600 : word.startsWith("m") ? 60 : 1;
  const seconds = Math.round(amount * scale);
  return seconds >= 1 && seconds <= MAX_WAIT ? seconds : null;
}
