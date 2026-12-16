import { afterEach, describe, expect, it } from "vitest";

import { entryUse, forgetLockedEntries, forgetUses, recentUses, rememberUse } from "./recent";

const HOUR = 60 * 60 * 1000;
const entry = (vault: number) => ({ vault, entry: "e" });

describe("recentUses", () => {
  afterEach(forgetUses);

  it("ranks by how often and how lately each was used", () => {
    const now = 10 * HOUR;
    rememberUse("a", undefined, now - 3 * HOUR);
    rememberUse("a", undefined, now - 3 * HOUR);
    rememberUse("a", undefined, now - 3 * HOUR);
    rememberUse("b", undefined, now - 1000);
    rememberUse("c", undefined, now - 2 * HOUR);
    rememberUse("c", undefined, now - 2 * HOUR);
    rememberUse("c", undefined, now - 2 * HOUR);
    // c: 3 uses at a quarter = 0.75; b: 1 use, fresh ≈ 1; a: 3 uses at an eighth = 0.375.
    expect(recentUses(new Set(), 5, now).map((use) => use.value)).toEqual(["b", "c", "a"]);
    expect(recentUses(new Set(), 2, now)).toHaveLength(2);
  });

  it("forgets an Entry as its Vault locks, and doesn't have it back once it unlocks", () => {
    rememberUse(entryUse(entry(1)), entry(1), 0);
    rememberUse("action", undefined, 0);
    expect(recentUses(new Set([1]), 5, 0).map((use) => use.value)).toEqual(["entry:1:e", "action"]);

    // The lock itself forgets it, whether or not the palette is looked at meanwhile.
    forgetLockedEntries(new Set());

    expect(recentUses(new Set([1]), 5, 0).map((use) => use.value)).toEqual(["action"]);
  });

  it("keeps of an Entry only which one it is", () => {
    rememberUse(entryUse(entry(1)), entry(1), 0);
    expect(recentUses(new Set([1]), 5, 0)).toEqual([{ value: "entry:1:e", entry: { vault: 1, entry: "e" } }]);
  });
});
