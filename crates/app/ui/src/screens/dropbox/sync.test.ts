import { describe, expect, it } from "vitest";

import { syncedWord } from "./sync";

describe("Sync now", () => {
  it("says how many Vaults started syncing, or that they are already", () => {
    expect(syncedWord(0)).toBe("Already syncing with Dropbox.");
    expect(syncedWord(1)).toBe("Syncing the Vault with Dropbox…");
    expect(syncedWord(3)).toBe("Syncing 3 Vaults with Dropbox…");
  });
});
