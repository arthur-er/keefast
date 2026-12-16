// Deleting a Group, from its right-click menu in the sidebar or the command palette while the
// list shows it. (The GPUI app did it from the Group's pane; Vault browser C has none.) The same
// menu sets Hidden from Agents (ADR 0016), the Group's one setting of its own.

import type { ReactNode } from "react";
import { Check, EyeOff, Pencil, Trash2 } from "lucide-react";

import { api, errorMessage } from "@/api";
import type { GroupNode } from "@/bindings";
import { useAgentSettings, useWorkspace } from "@/api/queries";
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuSeparator, ContextMenuTrigger, toast } from "@/kit";
import { groupHiddenFromAgents, showsGroupHiddenItem } from "@/screens/settings/hidden";
import { useAppCommand } from "@/shell/commands";
import { useKeysActive } from "@/shell/hooks";
import { useShell } from "@/shell/state";
import { useView } from "@/shell/view";

import { deleteGroup } from "./DeleteDialog";

/** A sidebar Group's right-click menu: rename it, mark it Hidden from Agents, delete it. */
export function GroupContextMenu({ vault, group, children }: { vault: number; group: GroupNode; children: ReactNode }) {
  const { actions } = useShell();
  const scope = useView()?.scope;
  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>{children}</ContextMenuTrigger>
      <ContextMenuContent className="w-[200px]">
        <ContextMenuItem icon={<Pencil />} onSelect={() => actions.renameGroup(`${vault}:${group.id}`)}>
          Rename
        </ContextMenuItem>
        <HiddenFromAgentsItem vault={vault} group={group.id} />
        <ContextMenuSeparator />
        <ContextMenuItem icon={<Trash2 />} danger onSelect={() => void deleteGroup(vault, group.id, actions, scope)}>
          Delete Group
        </ContextMenuItem>
      </ContextMenuContent>
    </ContextMenu>
  );
}

/** Marks the Group Hidden from Agents, or clears the mark. Offered only where Agents are in use,
 * or on a Group hidden already. A Group below one marked is hidden whatever its own mark says, so
 * its item shows ticked and can't be changed there. */
export function HiddenFromAgentsItem({ vault, group }: { vault: number; group: string }) {
  const settings = useAgentSettings(vault).data;
  if (!settings || !showsGroupHiddenItem(settings, group)) return null;
  const hidden = groupHiddenFromAgents(settings, group);
  const set = (on: boolean) =>
    void api.setGroupHiddenFromAgents(vault, group, on).catch((error) => toast(errorMessage(error), { icon: "error" }));
  return (
    <ContextMenuItem
      icon={<EyeOff />}
      trailing={hidden === "no" ? null : <Check className="ml-auto" aria-label="On" />}
      disabled={hidden === "byGroup"}
      onSelect={() => set(hidden !== "marked")}
    >
      {hidden === "byGroup" ? "Hidden from Agents, by a Group above" : "Hidden from Agents"}
    </ContextMenuItem>
  );
}

/** "Delete Group" in the command palette, for the Group the list shows (not the Vault's top
 * Group or its Recycle Bin). */
export function useDeleteGroupCommand() {
  const { actions } = useShell();
  const scope = useView()?.scope;
  const vault = useWorkspace().data?.vaults.find((v) => scope?.kind === "group" && v.id === scope.vault);
  const group = scope?.kind === "group" ? scope.group : null;
  const enabled = !!vault && vault.state === "unlocked" && group !== null && group !== vault.rootGroup && group !== vault.recycleBin;
  useAppCommand(
    {
      id: "deleteGroup",
      title: "Delete Group",
      section: "Group",
      icon: Trash2,
      enabled,
      run: () => {
        if (enabled && vault && group) void deleteGroup(vault.id, group, actions, scope);
      },
    },
    useKeysActive(),
  );
}
