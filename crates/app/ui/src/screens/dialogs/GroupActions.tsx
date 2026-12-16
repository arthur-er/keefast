// What a Group's right-click menu in the sidebar does (rename, a new subgroup, move, the Browser
// group, delete), and the command palette's Rename Group (F2) and Delete Group while the list
// shows it. (The GPUI app did these from the Group's pane; Vault browser C has none.)

import type { ReactNode } from "react";
import { FolderInput, FolderPlus, MousePointerClick, Pencil, Trash2 } from "lucide-react";

import { api, errorMessage } from "@/api";
import type { GroupId, GroupNode, VaultId } from "@/bindings";
import { useWorkspace } from "@/api/queries";
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuSeparator, ContextMenuTrigger, toast } from "@/kit";
import { SHORTCUTS } from "@/lib/shortcuts";
import { useAppCommand } from "@/shell/commands";
import { useKeysActive } from "@/shell/hooks";
import { type ShellActions, useShell } from "@/shell/state";
import { useView } from "@/shell/view";

import { deleteGroup } from "./DeleteDialog";

/** Makes "New Group" under `parent` and starts renaming it in the sidebar. */
export async function newSubgroup(vault: VaultId, parent: GroupId, actions: ShellActions) {
  try {
    const group = await api.createGroup(vault, parent, "New Group");
    actions.renameGroup(`${vault}:${group}`);
  } catch (error) {
    toast(errorMessage(error), { icon: "error" });
  }
}

/** Saves the sign-ins the Companion extension captures in this Group from now on. */
export async function makeBrowserGroup(vault: VaultId, group: GroupNode) {
  try {
    await api.setBrowserGroup(vault, group.id);
    toast(<>Sign-ins captured by the Companion extension now go to <b>{group.name}</b></>, { icon: MousePointerClick });
  } catch (error) {
    toast(errorMessage(error), { icon: "error" });
  }
}

/** A sidebar Group's right-click menu: rename it, give it a subgroup, move it, make it the
 * Browser group, delete it. */
export function GroupContextMenu({ vault, group, children }: { vault: number; group: GroupNode; children: ReactNode }) {
  const { actions } = useShell();
  const scope = useView()?.scope;
  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>{children}</ContextMenuTrigger>
      <ContextMenuContent className="w-[220px]">
        <ContextMenuItem icon={<Pencil />} shortcut={SHORTCUTS.renameGroup[0]} onSelect={() => actions.renameGroup(`${vault}:${group.id}`)}>
          Rename
        </ContextMenuItem>
        <ContextMenuItem icon={<FolderPlus />} onSelect={() => void newSubgroup(vault, group.id, actions)}>
          New subgroup
        </ContextMenuItem>
        <ContextMenuItem icon={<FolderInput />} onSelect={() => actions.openOverlay({ kind: "move", vault, item: { kind: "group", group: group.id } })}>
          Move Group…
        </ContextMenuItem>
        <ContextMenuItem icon={<MousePointerClick />} disabled={group.isBrowserGroup} onSelect={() => void makeBrowserGroup(vault, group)}>
          {group.isBrowserGroup ? "The Browser group" : "Set as Browser group"}
        </ContextMenuItem>
        <ContextMenuSeparator />
        <ContextMenuItem icon={<Trash2 />} danger onSelect={() => void deleteGroup(vault, group.id, actions, scope)}>
          Delete Group
        </ContextMenuItem>
      </ContextMenuContent>
    </ContextMenu>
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

/** "Rename Group" (F2) in the command palette, for the Group the list shows (not the Vault's top
 * Group, named as the Vault in its settings, or its Recycle Bin). */
export function useRenameGroupCommand() {
  const { actions } = useShell();
  const scope = useView()?.scope;
  const vault = useWorkspace().data?.vaults.find((v) => scope?.kind === "group" && v.id === scope.vault);
  const group = scope?.kind === "group" ? scope.group : null;
  const enabled = !!vault && vault.state === "unlocked" && group !== null && group !== vault.rootGroup && group !== vault.recycleBin;
  useAppCommand(
    {
      id: "renameGroup",
      title: "Rename Group",
      section: "Group",
      icon: Pencil,
      shortcut: SHORTCUTS.renameGroup,
      // F2 in a field is the field's.
      inFields: false,
      enabled,
      run: () => {
        if (enabled && vault && group) actions.renameGroup(`${vault.id}:${group}`);
      },
    },
    useKeysActive(),
  );
}
