import { describe, expect, it } from "vitest";

import type { GroupNode, VaultSummary } from "@/bindings";

import { jumpTargets } from "./jumps";

function vault(changes: Partial<VaultSummary> = {}): VaultSummary {
  return {
    id: 0, name: "Personal", location: { provider: "local", path: "/v/Personal.kdbx", name: "Personal", description: "/v/Personal.kdbx", keyFile: null },
    state: "unlocked", unsavedChanges: false, saving: false, saveFailed: false, syncStatus: null, lastSynced: null, entryCount: 1,
    rootGroup: "r", recycleBin: null, browserGroup: null, smartLists: { withTotp: 0, recentlyModified: 0, expired: 0 },
    tagColors: [], trouble: null, unwatched: null, ...changes,
  };
}

const node = (id: string, children: GroupNode[] = [], bin = false): GroupNode => ({
  id, name: id, entryCount: 0, totalEntries: 0, isRecycleBin: bin, inRecycleBin: bin, isBrowserGroup: false, children,
  icon: { kind: "standard", number: 48 },
});

describe("jumpTargets", () => {
  const tree = node("Personal", [node("Email", [node("Work mail")]), node("Recycle Bin", [node("Old")], true)]);

  it("goes to the Vault, its Smart lists, its Groups by path and its Recycle Bin, then tags and colours", () => {
    const jumps = jumpTargets([vault()], new Map([[0, tree]]), ["dev"]);
    expect(jumps.map((jump) => [jump.kind, jump.title])).toEqual([
      ["vault", "Personal"],
      ["smartList", "With TOTP"],
      ["smartList", "Recently modified"],
      ["smartList", "Expired"],
      ["group", "Personal / Email"],
      ["group", "Personal / Email / Work mail"],
      ["recycleBin", "Recycle Bin"],
      ["tag", "Tag dev"],
      ["color", "Red Entries"],
      ["color", "Orange Entries"],
      ["color", "Yellow Entries"],
      ["color", "Green Entries"],
      ["color", "Blue Entries"],
      ["color", "Violet Entries"],
    ]);
    expect(jumps.find((jump) => jump.kind === "recycleBin")?.scope).toEqual({ kind: "group", vault: 0, group: "Recycle Bin" });
    expect(new Set(jumps.map((jump) => jump.key)).size).toBe(jumps.length);
  });

  it("lists only the Vault itself while it is locked, and names the Vault when several are open", () => {
    const locked = vault({ id: 1, name: "Work", state: "locked" });
    const jumps = jumpTargets([vault(), locked], new Map([[0, tree], [1, node("Work", [node("Secret")])]]), []);
    expect(jumps.filter((jump) => jump.scope.kind !== "color" && "vault" in jump.scope && jump.scope.vault === 1).map((jump) => jump.title)).toEqual(["Work"]);
    expect(jumps.find((jump) => jump.kind === "smartList")?.vaultName).toBe("Personal");
    expect(jumps.find((jump) => jump.kind === "recycleBin")?.vaultName).toBe("Personal");
  });
});
