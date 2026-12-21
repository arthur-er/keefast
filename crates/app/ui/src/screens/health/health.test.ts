import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it } from "vitest";

import { unwrap } from "@/api";
import { createMockBackend } from "@/api/mock";
import { forgetHealthOfLockedVaults, keys } from "@/api/queries";
import type { VaultHealthView } from "@/bindings";

import { entriesToCheck, sectionCount, sectionSets } from "./health";

const HEALTH: VaultHealthView = {
  checked: 9,
  reused: [["a", "b"], ["c", "d", "e"]],
  weak: ["a", "f"],
  empty: [],
  expiring: ["g"],
  cards: ["h"],
};

describe("Password health", () => {
  it("counts each Entry once, however many sections it is under", () => {
    expect(entriesToCheck(HEALTH)).toBe(8);
    expect(entriesToCheck({ ...HEALTH, reused: [], weak: [], expiring: [], cards: [] })).toBe(0);
  });

  it("keeps each set of reused Entries apart", () => {
    expect(sectionSets(HEALTH, "reused")).toEqual([["a", "b"], ["c", "d", "e"]]);
    expect(sectionCount(HEALTH, "reused")).toBe(5);
    expect(sectionSets(HEALTH, "empty")).toEqual([]);
    expect(sectionSets(HEALTH, "weak")).toEqual([["a", "f"]]);
  });

  it("is worked out by the mock as the backend does, by Entry id only", async () => {
    const api = unwrap(createMockBackend().commands);
    const snapshot = await api.getWorkspace();
    const titles = async (vault: number, ids: string[]) => {
      const entries = await api.listEntries({ scope: { kind: "vault", vault }, search: "", sort: "title", reversed: false });
      return ids.map((id) => entries.find((entry) => entry.id === id)?.title);
    };
    const personal = snapshot.vaults.find((vault) => vault.name === "Personal")!;
    const health = (await api.getVaultHealth(personal.id))!;
    expect(await Promise.all(health.reused.map((set) => titles(personal.id, set)))).toEqual([["Netflix", "Spotify"]]);
    expect(await titles(personal.id, health.weak)).toContain("Nubank");
    expect(await titles(personal.id, health.expiring)).toEqual(["Amazon"]);
    // The Card's expiry is years away; Old Yahoo is in the Recycle Bin.
    expect(health.cards).toEqual([]);
    // Nubank Ultravioleta, a Card with its bank's site and no password, needs none.
    expect(health.empty).toEqual([]);
    expect(JSON.stringify(health)).not.toMatch(/password123|couch-popcorn|8271/);

    const work = snapshot.vaults.find((vault) => vault.name === "Work")!;
    const workHealth = (await api.getVaultHealth(work.id))!;
    expect(await titles(work.id, workHealth.cards)).toEqual(["Company Visa"]);

    const locked = snapshot.vaults.find((vault) => vault.state === "locked")!;
    expect(await api.getVaultHealth(locked.id)).toBeNull();
  });

  it("goes from the cache once its Vault isn't unlocked", async () => {
    const api = unwrap(createMockBackend().commands);
    const client = new QueryClient();
    const snapshot = await api.getWorkspace();
    for (const vault of snapshot.vaults) client.setQueryData(keys.vaultHealth(vault.id), HEALTH);
    const personal = snapshot.vaults.find((vault) => vault.name === "Personal")!;

    await api.lockVault(personal.id);
    forgetHealthOfLockedVaults(client, await api.getWorkspace());

    const kept = snapshot.vaults.filter((vault) => client.getQueryData(keys.vaultHealth(vault.id)) !== undefined).map((vault) => vault.name);
    expect(kept).toEqual(["Work"]);
  });
});
