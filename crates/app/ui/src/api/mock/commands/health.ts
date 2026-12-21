// The mock's Password health, worked out as crates/app/src/commands/health.rs does: the Entries
// outside the Recycle Bin that share a password, have a weak or empty one, expire within 30 days,
// or have a Card its Plugin says has expired or expires soon. Entries by id only.

import type { Commands } from "@/api/backend";
import type { VaultHealthView } from "@/bindings";
import { command } from "../command";
import type { MockContext } from "../context";
import type { MockVault } from "../data";
import { inBin, now } from "../model";
import { dateDue } from "../plugins";
import { estimateStrength } from "./generator";

/** How soon an Entry expires to be expiring, as the Workspace's `EXPIRING_SOON`. */
const EXPIRING_SOON = 30 * 24 * 60 * 60;

/** Whether a password is a field reference to another Entry's, `{REF:…}` in any case, which
 * that Entry is checked for. */
const isReference = (password: string) => password.slice(0, 5).toUpperCase() === "{REF:";

export async function vaultHealth(v: MockVault, runs: (id: string) => boolean): Promise<VaultHealthView> {
  const entries = v.entries.filter((e) => !inBin(v, e.group));
  const own = entries.filter((e) => !isReference(e.password));
  const byPassword = new Map<string, string[]>();
  for (const e of own) if (e.password) byPassword.set(e.password, [...(byPassword.get(e.password) ?? []), e.id]);
  const cards: string[] = [];
  for (const e of entries) if (await dateDue(e.fields, runs, new Date(now() * 1000))) cards.push(e.id);
  return {
    checked: entries.length,
    reused: [...byPassword.values()].filter((ids) => ids.length > 1),
    weak: own.filter((e) => e.password && estimateStrength(e.password).score === "weak").map((e) => e.id),
    empty: own.filter((e) => !e.password && e.username.trim()).map((e) => e.id),
    expiring: entries.filter((e) => e.expires !== null && e.expires <= now() + EXPIRING_SOON).map((e) => e.id),
    cards,
  };
}

/** The Password health command, over the mock's shared state. */
export function healthCommands(ctx: MockContext) {
  return {
    getVaultHealth: command(async (vault: number) => {
      const v = ctx.vault(vault, false);
      // A Vault locking is hidden as a locked one is.
      return v.locked || ctx.state.pendingLock?.vault === v.id ? null : vaultHealth(v, ctx.plugins.runs);
    }),
  } satisfies Partial<Commands>;
}
