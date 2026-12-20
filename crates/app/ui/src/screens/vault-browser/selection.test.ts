import { describe, expect, it } from "vitest";

import { markRange, toggleMark } from "./selection";

const shown = ["a", "b", "c", "d"].map((id) => ({ vault: 1, id }));

describe("selecting several Entries", () => {
  it("Ctrl + click adds the Entry to the one selected, and takes it away again", () => {
    const marked = toggleMark(new Set(), shown[2]!, { vault: 1, entry: "a" });
    expect([...marked]).toEqual(["1:a", "1:c"]);
    expect([...toggleMark(marked, shown[2]!, { vault: 1, entry: "a" })]).toEqual(["1:a"]);
  });

  it("Shift + click takes the run from the selected Entry, either way", () => {
    expect([...markRange(shown, { vault: 1, entry: "b" }, shown[3]!)]).toEqual(["1:b", "1:c", "1:d"]);
    expect([...markRange(shown, { vault: 1, entry: "d" }, shown[1]!)]).toEqual(["1:b", "1:c", "1:d"]);
    expect([...markRange(shown, null, shown[1]!)]).toEqual(["1:b"]);
  });
});
