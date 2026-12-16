// Syncing by hand, with word of what started: the toolbar's Sync now, the Sync status's Retry,
// and checking a Vault file the OS doesn't watch. A sync or check that fails is announced on its
// own (`saveFailed`).

import { RefreshCw } from "lucide-react";

import { api, errorMessage } from "@/api";
import type { VaultId } from "@/bindings";
import { toast } from "@/kit";

/** Checks every Dropbox Vault now, saying how many started. */
export async function syncNow(): Promise<void> {
  try {
    const started = await api.syncNow();
    toast(syncedWord(started), { icon: RefreshCw });
  } catch (error) {
    toast(errorMessage(error), { icon: "error" });
  }
}

export function syncedWord(started: number): string {
  if (started === 0) return "Already syncing with Dropbox.";
  return `Syncing ${started === 1 ? "the Vault" : `${started} Vaults`} with Dropbox…`;
}

/** Checks the Vault's Vault file for changes made elsewhere now. */
export async function checkVaultFile(vault: VaultId, name: string): Promise<void> {
  try {
    const started = await api.checkVaultFile(vault);
    toast(started ? `Checking ${name}'s Vault file for changes…` : `${name} is being saved, which checks its Vault file too.`, { icon: RefreshCw });
  } catch (error) {
    toast(errorMessage(error), { icon: "error" });
  }
}
