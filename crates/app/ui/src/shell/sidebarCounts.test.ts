import { describe, expect, it } from "vitest";

import type { EntrySummary } from "@/bindings";

import { countColors, countTags } from "./Sidebar";

const entry = (vault: number, tags: string[], extra: Partial<EntrySummary> = {}) =>
  ({ vault, tags, color: null, inRecycleBin: false, ...extra }) as EntrySummary;

describe("the sidebar's tag and colour counts", () => {
  const entries = [
    entry(1, ["dev"], { color: "red" }),
    entry(1, ["dev", "2fa"]),
    entry(2, ["dev"], { color: "red" }),
    entry(1, ["old", "dev"], { inRecycleBin: true, color: "blue" }),
  ];

  it("lists the Vault's tags and counts each as its Tag scope lists it: across Vaults, outside the Recycle Bin", () => {
    expect(countTags(entries, 1)).toEqual([
      ["dev", 3],
      ["2fa", 1],
    ]);
  });

  it("counts each colour as its Colour scope lists it", () => {
    expect(countColors(entries)).toEqual({ red: 2 });
  });
});
