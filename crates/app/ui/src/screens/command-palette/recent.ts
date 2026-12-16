// What command palette A ran lately, to list first while nothing is typed: ranked by frecency,
// how often and how lately each was used. Kept in memory for this session only, never written
// anywhere. Of an Entry only which one it is is kept, and that is forgotten once its Vault isn't
// unlocked: what the palette shows of it is read afresh each time.

import type { EntryKey, VaultId } from "@/bindings";

interface Use {
  count: number;
  /** Milliseconds since 1970. */
  last: number;
  /** For an Entry, which one. */
  entry?: EntryKey;
}

const uses = new Map<string, Use>();

/** An hour: how fast an old use stops counting. */
const HALF_LIFE_MS = 60 * 60 * 1000;

/** What an Entry's use is remembered under. */
export function entryUse(entry: EntryKey): string {
  return `entry:${entry.vault}:${entry.entry}`;
}

/** Remembers that the palette ran `value` (an action's, or an Entry's [`entryUse`]). */
export function rememberUse(value: string, entry?: EntryKey, at = Date.now()) {
  const known = uses.get(value);
  uses.set(value, { count: (known?.count ?? 0) + 1, last: at, entry: entry ?? known?.entry });
}

/** How much a use counts now: each one, halved for every hour since the last. */
function frecency(use: Use, at: number): number {
  return use.count * 0.5 ** ((at - use.last) / HALF_LIFE_MS);
}

/** Forgets the Entries of every Vault not in `unlocked`: a Vault that locks takes them with it,
 * and unlocking it again doesn't bring them back. */
export function forgetLockedEntries(unlocked: ReadonlySet<VaultId>) {
  for (const [value, use] of uses) {
    if (use.entry && !unlocked.has(use.entry.vault)) uses.delete(value);
  }
}

/** The values used, best first, at most `limit`; Entries only of the Vaults in `unlocked`. */
export function recentUses(unlocked: ReadonlySet<VaultId>, limit = 5, at = Date.now()): { value: string; entry?: EntryKey }[] {
  forgetLockedEntries(unlocked);
  return [...uses.entries()]
    .sort(([, a], [, b]) => frecency(b, at) - frecency(a, at) || b.last - a.last)
    .slice(0, limit)
    .map(([value, use]) => ({ value, entry: use.entry }));
}

/** Forgets every use, as for a test. */
export function forgetUses() {
  uses.clear();
}
