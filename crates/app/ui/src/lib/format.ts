// Dates and addresses as the screens show them (DESIGN.md: "Oct 7", "Apr 18, 2021").

const DAY = 86400;

/** A date as "Oct 7" this year, "Apr 18, 2021" in another. Times are seconds since 1970, UTC. */
export function formatDate(seconds: number, now = Date.now() / 1000): string {
  const date = new Date(seconds * 1000);
  const thisYear = new Date(now * 1000).getFullYear() === date.getFullYear();
  return date.toLocaleDateString("en", {
    month: "short",
    day: "numeric",
    ...(thisYear ? {} : { year: "numeric" }),
  });
}

/** Whole days from `now` to `seconds`, counted in calendar days of the local time zone. */
export function daysUntil(seconds: number, now = Date.now() / 1000): number {
  const midnight = (s: number) => {
    const date = new Date(s * 1000);
    return Date.UTC(date.getFullYear(), date.getMonth(), date.getDate()) / 1000;
  };
  return Math.round((midnight(seconds) - midnight(now)) / DAY);
}

/** How an Entry's expiry reads: none, past, soon (within 30 days), or later. */
export type Expiry =
  | { kind: "never" }
  | { kind: "expired"; date: string }
  | { kind: "soon"; date: string; days: number }
  | { kind: "later"; date: string };

export function describeExpiry(expires: number | null, expired: boolean, now = Date.now() / 1000): Expiry {
  if (expires === null) return { kind: "never" };
  const date = formatDate(expires, now);
  if (expired || expires <= now) return { kind: "expired", date };
  const days = daysUntil(expires, now);
  return days <= 30 ? { kind: "soon", date, days } : { kind: "later", date };
}

/** How long before `now` a time was: "just now", "5 min ago", "2 hours ago", "3 days ago". Times
 * are seconds since 1970, UTC; one ahead of `now`, from a clock a little off, is just now. */
export function timeAgo(seconds: number, now = Date.now() / 1000): string {
  const minutes = Math.floor((now - seconds) / 60);
  if (minutes < 1) return "just now";
  if (minutes < 60) return `${minutes} min ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return hours === 1 ? "1 hour ago" : `${hours} hours ago`;
  const days = Math.floor(hours / 24);
  return days === 1 ? "1 day ago" : `${days} days ago`;
}

/** The host of a URL ("github.com"), or the URL as it is when it has none. */
export function hostOf(url: string): string {
  const trimmed = url.trim();
  try {
    const host = new URL(trimmed).host;
    if (host) return host;
  } catch {
    // Not absolute: a bare host such as "github.com/login" reads as itself.
  }
  return trimmed.replace(/^[a-z][a-z0-9+.-]*:\/\//i, "").replace(/\/.*$/, "");
}

/** A byte count as "1.2 KB" or "411 B". */
export function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

/** The exact date and time, for a tooltip on a short date: "Oct 7, 2026, 14:32:05". */
export function formatDateTime(seconds: number): string {
  return new Date(seconds * 1000).toLocaleString("en", {
    year: "numeric",
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hourCycle: "h23",
  });
}

/** Text split into runs of plain text and the `http://` and `https://` addresses in it, which
 * stop at whitespace, quotes and angle brackets, and leave out punctuation that ends a sentence
 * after them. They stop too at a control character and at one that reorders the text shown
 * (Unicode's bidirectional formatting), so a link never reads as another address. Any other
 * scheme stays text. */
export function linkRuns(text: string): { text: string; link: boolean }[] {
  const runs: { text: string; link: boolean }[] = [];
  const pattern = /https?:\/\/[^\s<>"'`\u0000-\u001F\u007F-\u009F\u061C\u200E\u200F\u202A-\u202E\u2066-\u2069]+/gi;
  let at = 0;
  for (const match of text.matchAll(pattern)) {
    let url = match[0];
    // "(see https://a.example/x)." ends with ")." that the address hasn't, unless it opened one.
    while (/[.,;:!?)\]}]$/.test(url) && !(url.endsWith(")") && url.split("(").length > url.split(")").length - 1)) url = url.slice(0, -1);
    if (!/^https?:\/\/./i.test(url)) continue;
    if (match.index > at) runs.push({ text: text.slice(at, match.index), link: false });
    runs.push({ text: url, link: true });
    at = match.index + url.length;
  }
  if (at < text.length) runs.push({ text: text.slice(at), link: false });
  return runs;
}

/** The parts of `text` around the first case-insensitive occurrence of `query`, to mark it. */
export function highlight(text: string, query: string): { before: string; match: string; after: string } | null {
  const needle = query.trim().toLowerCase();
  if (!needle) return null;
  const at = text.toLowerCase().indexOf(needle);
  if (at < 0) return null;
  return { before: text.slice(0, at), match: text.slice(at, at + needle.length), after: text.slice(at + needle.length) };
}
