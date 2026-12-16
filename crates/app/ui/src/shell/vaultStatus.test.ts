import { describe, expect, it } from "vitest";

import type { VaultSummary } from "@/bindings";

import { storageLine, syncDetails, toolbarStatus, vaultStatus } from "./vaultStatus";

function vault(changes: Partial<VaultSummary> = {}): VaultSummary {
  return {
    id: 0, name: "Personal", location: { provider: "local", path: "/v/Personal.kdbx", name: "Personal", description: "/v/Personal.kdbx", keyFile: null },
    state: "unlocked", unsavedChanges: false, saving: false, saveFailed: false, syncStatus: null, lastSynced: null, entryCount: 1,
    rootGroup: "r", recycleBin: null, browserGroup: null, smartLists: { withTotp: 0, recentlyModified: 0, expired: 0 },
    tagColors: [], trouble: null, unwatched: null, ...changes,
  };
}

describe("vaultStatus", () => {
  it("puts saving and failures before sync", () => {
    expect(vaultStatus(vault()).text).toBe("All changes saved");
    expect(vaultStatus(vault({ unsavedChanges: true })).short).toBe("Unsaved");
    expect(vaultStatus(vault({ saveFailed: true, syncStatus: "synced" })).tone).toBe("failed");
    expect(vaultStatus(vault({ syncStatus: "offline" })).text).toBe("Offline");
    expect(vaultStatus(vault({ state: "locked" })).text).toBe("Locked");
  });

  it("says the Storage provider in the switcher", () => {
    expect(storageLine(vault())).toBe("Local · Saved");
    const dropbox = vault({ syncStatus: "synced", location: { provider: "dropbox", path: "/W.kdbx", name: "W", description: "Dropbox: /W.kdbx", keyFile: null } });
    expect(storageLine(dropbox)).toBe("Dropbox · Synced");
  });

  it("tells a locked Dropbox Vault from a locked local one", () => {
    const locked = { state: "locked", syncStatus: null } as const;
    expect(storageLine(vault(locked))).toBe("Locked");
    const dropbox = { provider: "dropbox", path: "/W.kdbx", name: "W", description: "Dropbox: /W.kdbx", keyFile: null } as const;
    expect(storageLine(vault({ ...locked, location: dropbox }))).toBe("Dropbox · Locked");
  });
});

describe("toolbarStatus", () => {
  it("shows the shown Vault, or what needs attention elsewhere", () => {
    const work = vault({ id: 1, unsavedChanges: true });
    expect(toolbarStatus([vault(), work], vault()).text).toBe("All changes saved");
    expect(toolbarStatus([vault(), work], undefined).text).toBe("Unsaved changes");
    expect(toolbarStatus([vault()], vault({ state: "locked" })).text).toBe("All changes saved");
  });
});

describe("the Sync status the Toolbar tells in full", () => {
  const local = vault();
  const work = vault({ id: 1, name: "Work", syncStatus: "synced" });
  const shared = vault({ id: 2, name: "Shared", syncStatus: "offline", trouble: { reason: "Dropbox no longer lets keefast in.", reconnect: true } });

  it("is the Vault shown's, or every Dropbox Vault's with none shown", () => {
    expect(syncDetails([local, work], work)).toEqual([work]);
    expect(syncDetails([local, work], local)).toEqual([]);
    expect(syncDetails([local, work, shared], undefined)).toEqual([work, shared]);
  });

  it("has a Dropbox Vault that failed whichever Vault is shown, to say why and offer Reconnect", () => {
    expect(syncDetails([local, work, shared], local)).toEqual([shared]);
    expect(syncDetails([local, work, shared], work)).toEqual([work, shared]);
  });

  it("leaves a locked Vault out", () => {
    expect(syncDetails([{ ...shared, state: "locked" }], undefined)).toEqual([]);
  });
});

