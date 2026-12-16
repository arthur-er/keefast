// Where command palette A can take the user: every Vault, each unlocked Vault's Groups, Smart
// lists and Recycle Bin, every tag and every colour, as the sidebar lists them. Going to one
// shows its Entries in the list, through `ShellActions.leave` so the Entry editor asks first.

import type { Color, GroupNode, Scope, VaultId, VaultSummary } from "@/bindings";
import { COLOR_NAMES, COLORS } from "@/shell/Sidebar";
import { SMART_LISTS } from "@/shell/smartLists";

export type JumpKind = "vault" | "group" | "smartList" | "recycleBin" | "tag" | "color";

export interface Jump {
  /** Unique among jumps. */
  key: string;
  kind: JumpKind;
  /** What the palette lists and matches the query with: "Personal / Email", "Tag dev". */
  title: string;
  /** The Vault it is in, when it is in one and other Vaults are open: told apart by it. */
  vaultName: string | null;
  scope: Scope;
  color?: Color;
}

/** The places to go to. `groups` has each unlocked Vault's Group tree, when loaded. */
export function jumpTargets(vaults: readonly VaultSummary[], groups: ReadonlyMap<VaultId, GroupNode>, tags: readonly string[]): Jump[] {
  const several = vaults.length > 1;
  const jumps: Jump[] = [];
  for (const vault of vaults) {
    jumps.push({ key: `vault:${vault.id}`, kind: "vault", title: vault.name, vaultName: null, scope: { kind: "vault", vault: vault.id } });
    if (vault.state !== "unlocked") continue;
    const inVault = several ? vault.name : null;
    for (const smart of SMART_LISTS) {
      jumps.push({ key: `smart:${vault.id}:${smart.list}`, kind: "smartList", title: smart.label, vaultName: inVault, scope: { kind: "smartList", vault: vault.id, list: smart.list } });
    }
    const root = groups.get(vault.id);
    if (!root) continue;
    const walk = (group: GroupNode, path: string[]) => {
      if (group.isRecycleBin) {
        jumps.push({ key: `bin:${vault.id}`, kind: "recycleBin", title: "Recycle Bin", vaultName: inVault, scope: { kind: "group", vault: vault.id, group: group.id } });
        return;
      }
      const here = [...path, group.name];
      // The top Group is the Vault, listed above.
      if (path.length > 0) {
        jumps.push({ key: `group:${vault.id}:${group.id}`, kind: "group", title: here.join(" / "), vaultName: null, scope: { kind: "group", vault: vault.id, group: group.id } });
      }
      group.children.forEach((child) => walk(child, here));
    };
    walk(root, []);
  }
  for (const tag of tags) jumps.push({ key: `tag:${tag}`, kind: "tag", title: `Tag ${tag}`, vaultName: null, scope: { kind: "tag", tag } });
  for (const color of COLORS) {
    jumps.push({ key: `color:${color}`, kind: "color", title: `${COLOR_NAMES[color]} Entries`, vaultName: null, scope: { kind: "color", color }, color });
  }
  return jumps;
}
