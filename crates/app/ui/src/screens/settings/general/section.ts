// What every General Settings section is: a function from what the page knows to the section it
// shows, or to null where it doesn't show. `GeneralSettings.tsx` lists them in order, so a new
// setting is a new file here and one entry in that list.

import { useCallback } from "react";
import { useQueryClient } from "@tanstack/react-query";

import { errorMessage } from "@/api";
import { keys } from "@/api/queries";
import type { AppSettings, WorkspaceSnapshot } from "@/bindings";
import { toast } from "@/kit";
import type { ShellActions } from "@/shell/state";

import type { SettingsSection } from "../SettingsLayout";

/** Shows a change at once, and keeps it with `keep`; a change that fails is undone. */
export type Change = (patch: Partial<AppSettings>, keep: () => Promise<unknown>) => void;

/** What the page knows when it builds its sections. */
export interface GeneralContext {
  settings: AppSettings;
  snapshot: WorkspaceSnapshot | undefined;
  change: Change;
  actions: ShellActions;
}

/** One section of General Settings. It is called while the page builds its sections, not
 * rendered, so it calls no hooks: its items' `render` functions do. */
export type GeneralSection = (context: GeneralContext) => SettingsSection | null;

export const fail = (error: unknown) => toast(errorMessage(error), { icon: "error" });

export function useChange(): Change {
  const client = useQueryClient();
  return useCallback(
    (patch, keep) => {
      client.setQueryData<AppSettings>(keys.settings, (settings) => settings && { ...settings, ...patch });
      keep().catch((error) => {
        fail(error);
        void client.invalidateQueries({ queryKey: keys.settings });
      });
    },
    [client],
  );
}

/** Whether any Vault is unlocked. Before one is (General Settings shows in Open a Vault),
 * Plugins and Agent hosts can't be reached yet. */
export const anyUnlocked = (snapshot: WorkspaceSnapshot | undefined) => snapshot?.vaults.some((vault) => vault.state === "unlocked") ?? false;
