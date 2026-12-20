// The mock's Group commands, the Recycle Bin and the Browser group among them.

import type { Commands } from "@/api/backend";
import type { GroupNode } from "@/bindings";
import { command, MockError } from "../command";
import type { MockContext } from "../context";
import type { MockGroup, MockVault } from "../data";
import { descendants, group, groupIcon, inBin } from "../model";

function groupNode(v: MockVault, g: MockGroup, bin: boolean): GroupNode {
  const isBin = g.id === v.recycleBin;
  const below = descendants(v, g.id);
  return {
    id: g.id,
    name: g.name,
    icon: groupIcon(g),
    entryCount: v.entries.filter((e) => e.group === g.id).length,
    totalEntries: v.entries.filter((e) => below.has(e.group)).length,
    isRecycleBin: isBin,
    inRecycleBin: bin || isBin,
    isBrowserGroup: v.browserGroup === g.id,
    children: v.groups.filter((c) => c.parent === g.id).map((c) => groupNode(v, c, bin || isBin)),
  };
}

/** The Group commands, over the mock's shared state. */
export function groupCommands(ctx: MockContext) {
  const { vault, edited } = ctx;

  return {
    listGroups: command((id) => {
      const v = vault(id);
      return groupNode(v, v.groups.find((g) => g.parent === null)!, false);
    }),
    createGroup: command((id, parent, name) => {
      const v = vault(id);
      group(v, parent);
      const made = `g${ctx.state.nextId++}`;
      v.groups.push({ id: made, name, parent });
      edited(v);
      return made;
    }),
    renameGroup: command((id, groupId, name) => {
      const v = vault(id);
      group(v, groupId).name = name;
      edited(v);
      return null;
    }),
    moveGroup: command((id, groupId, to) => {
      const v = vault(id);
      const g = group(v, groupId);
      if (g.parent === null) throw new MockError("invalid", "The top Group of a Vault cannot be moved or deleted.");
      if (descendants(v, groupId).has(to)) throw new MockError("invalid", "A Group cannot be moved into itself or its subgroups.");
      group(v, to);
      g.parent = to;
      edited(v);
      return null;
    }),
    deleteGroup: command((id, groupId) => {
      const v = vault(id);
      const g = group(v, groupId);
      if (g.parent === null) throw new MockError("invalid", "The top Group of a Vault cannot be moved or deleted.");
      if (v.recycleBin && v.recycleBinEnabled && !inBin(v, groupId)) {
        g.parent = v.recycleBin;
      } else {
        const gone = descendants(v, groupId);
        v.groups = v.groups.filter((x) => !gone.has(x.id));
        v.entries = v.entries.filter((e) => !gone.has(e.group));
      }
      edited(v);
      return null;
    }),
    deletesGroupForGood: command((id, groupId) => {
      const v = vault(id);
      return !v.recycleBin || !v.recycleBinEnabled || inBin(v, groupId);
    }),
    emptyRecycleBin: command((id) => {
      const v = vault(id);
      if (!v.recycleBin) return { entries: 0, groups: 0 };
      const inside = descendants(v, v.recycleBin);
      inside.delete(v.recycleBin);
      const entries = v.entries.filter((e) => e.group === v.recycleBin || inside.has(e.group)).length;
      if (entries === 0 && inside.size === 0) return { entries: 0, groups: 0 };
      v.entries = v.entries.filter((e) => e.group !== v.recycleBin && !inside.has(e.group));
      v.groups = v.groups.filter((g) => !inside.has(g.id));
      if (ctx.state.view.entry && ctx.state.view.entry.vault === id && !v.entries.some((e) => e.id === ctx.state.view.entry!.entry)) {
        ctx.state.view = { ...ctx.state.view, entry: null };
      }
      edited(v);
      return { entries, groups: inside.size };
    }),
    setBrowserGroup: command((id, groupId) => {
      const v = vault(id);
      if (inBin(v, groupId)) throw new MockError("invalid", "Entries from the browser can't be saved in the Recycle Bin.");
      v.browserGroup = groupId;
      edited(v);
      return null;
    }),
  } satisfies Partial<Commands>;
}
