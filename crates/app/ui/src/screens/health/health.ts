// What a Vault's Password Health page says about what the backend found (`VaultHealthView`):
// its sections, in order, and how many Entries need the user's attention. The backend names
// Entries by id only; the page reads their titles from the Entry list it already has.

import type { EntryId, VaultHealthView } from "@/bindings";

export type HealthSectionId = "reused" | "weak" | "empty" | "expiring" | "cards";

export const HEALTH_SECTIONS: readonly { id: HealthSectionId; name: string; desc: string; clear: string }[] = [
  {
    id: "reused",
    name: "Reused passwords",
    desc: "Entries sharing a password: a leak at one site opens the others. Give each its own.",
    clear: "No two Entries share a password.",
  },
  {
    id: "weak",
    name: "Weak passwords",
    desc: "Short or predictable passwords, guessed in moments offline. Generate a new one.",
    clear: "No weak passwords.",
  },
  {
    id: "empty",
    name: "Empty passwords",
    desc: "Sign-ins with a username or URL but no password.",
    clear: "Every sign-in has a password.",
  },
  {
    id: "expiring",
    name: "Expired or expiring",
    desc: "Entries that have expired, or expire within 30 days.",
    clear: "Nothing expires in the next 30 days.",
  },
  {
    id: "cards",
    name: "Cards",
    desc: "Cards that have expired or expire soon, as the Card Plugin says.",
    clear: "No Card has expired or expires soon.",
  },
];

/** The Entries under a section, each set of reused ones apart. */
export function sectionSets(health: VaultHealthView, section: HealthSectionId): EntryId[][] {
  if (section === "reused") return health.reused;
  const entries = health[section];
  return entries.length > 0 ? [entries] : [];
}

/** How many Entries a section has. */
export function sectionCount(health: VaultHealthView, section: HealthSectionId): number {
  return sectionSets(health, section).reduce((sum, set) => sum + set.length, 0);
}

/** How many Entries need the user's attention: each once, however many sections it is under. */
export function entriesToCheck(health: VaultHealthView): number {
  return new Set(HEALTH_SECTIONS.flatMap(({ id }) => sectionSets(health, id).flat())).size;
}
