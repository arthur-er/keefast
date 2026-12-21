// The mock's copies of a Vault: an encrypted copy of it or of one Group, and the unencrypted CSV
// and emergency sheet. Nothing is written; the copies the mock "wrote" are kept in
// `ctx.state.copies`, newest last, for tests to read.

import type { Commands } from "@/api/backend";
import { command, MockError, notFound } from "../command";
import type { MockContext } from "../context";

/** The mock's Vault copy commands, over its shared state. */
export function copyCommands(ctx: MockContext) {
  const { vault } = ctx;

  /** Refuses an open Vault's own file as where a copy goes, as the backend does. */
  function checkTarget(id: number, path: string) {
    if (!path.trim()) throw new MockError("invalid", "Choose where to save it.");
    if (path === vault(id).location.path) {
      throw new MockError("invalid", "This is the Vault's own Vault file. Choose another file to save the copy to.");
    }
    if (ctx.state.vaults.some((v) => v.id !== id && v.location.path === path)) {
      throw new MockError("invalid", "This is the Vault file of an open Vault. Choose another file to save the copy to.");
    }
  }

  const lockedMeanwhile = () =>
    new MockError("notFound", "The Vault locked or closed before the copy was written, so nothing was written.");

  return {
    chooseVaultCopyFile: command((id, format, group) => {
      const v = vault(id);
      const picked = group !== null ? v.groups.find((g) => g.id === group && g.parent !== null) : undefined;
      const name = picked ? `${v.name} - ${picked.name}` : v.name;
      switch (format) {
        case "kdbx":
          return `~/Backups/${name} copy.kdbx`;
        case "csv":
          return `~/Backups/${name}.csv`;
        case "emergencySheet":
          return `~/Backups/${name} emergency sheet.html`;
      }
      return null;
    }),
    // Encrypting the copy runs key derivation, which takes a moment; a Vault that locks
    // meanwhile writes nothing.
    saveVaultCopy: command(async (id, path, group) => {
      checkTarget(id, path);
      const v = vault(id);
      if (v.locked) throw lockedMeanwhile();
      if (group !== null) {
        if (!v.groups.some((g) => g.id === group)) throw notFound();
        let at: string | null = group;
        while (at !== null) {
          if (at === v.recycleBin) throw new MockError("invalid", "The Recycle Bin can't be copied on its own. Choose another Group.");
          at = v.groups.find((g) => g.id === at)?.parent ?? null;
        }
      }
      await new Promise((resolve) => setTimeout(resolve, 900));
      if (vault(id).locked) throw lockedMeanwhile();
      ctx.state.copies.push({ vault: id, path, format: "kdbx", group });
      return null;
    }),
    exportVault: command((id, path, format) => {
      checkTarget(id, path);
      if (vault(id).locked) throw lockedMeanwhile();
      ctx.state.copies.push({ vault: id, path, format, group: null });
      return null;
    }),
  } satisfies Partial<Commands>;
}
