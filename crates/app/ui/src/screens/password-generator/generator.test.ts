import { describe, expect, it } from "vitest";

import type { GeneratorOptions } from "@/bindings";

import { applyPreset, classCount, presetOf, segments, sliderRange, toggleClass } from "./generator";

const options: GeneratorOptions = {
  mode: "characters",
  characters: { length: 3, lowercase: true, uppercase: false, digits: false, symbols: false, excludeLookalikes: false, exclude: "" },
  passphrase: { words: 6, separator: "-", capitalize: false, digit: false },
};

describe("segments", () => {
  it("colours digits and symbols apart from letters", () => {
    expect(segments("ab12!?c", options)).toEqual([
      { text: "ab", kind: "plain" },
      { text: "12", kind: "digit" },
      { text: "!?", kind: "symbol" },
      { text: "c", kind: "plain" },
    ]);
  });

  it("shows a passphrase's separators apart from its words", () => {
    expect(segments("maple-orbit", { ...options, mode: "passphrase" })).toEqual([
      { text: "maple", kind: "plain" },
      { text: "-", kind: "separator" },
      { text: "orbit", kind: "plain" },
    ]);
  });
});

describe("toggleClass", () => {
  it("grows the length to fit every class turned on", () => {
    const one = { ...options, characters: { ...options.characters, length: 1 } };
    const next = toggleClass(toggleClass(one, "digits"), "symbols");
    expect(classCount(next)).toBe(3);
    expect(next.characters.length).toBe(3);
  });

  it("can turn every class off, which the generator then refuses", () => {
    expect(classCount(toggleClass(options, "lowercase"))).toBe(0);
  });
});

describe("sliderRange", () => {
  it("covers lengths from one per class up to 64, and up to 12 words", () => {
    const limits = { maxLength: 256, maxWords: 40, symbols: "", lookalikes: "" };
    expect(sliderRange(toggleClass(options, "digits"), limits)).toEqual({ min: 2, max: 64 });
    expect(sliderRange({ ...options, mode: "passphrase" }, limits)).toEqual({ min: 1, max: 12 });
  });
});

describe("presets", () => {
  it("make the passwords they are named for", () => {
    expect(applyPreset(options, "strong").characters).toMatchObject({ length: 20, lowercase: true, uppercase: true, digits: true, symbols: true });
    expect(applyPreset(options, "alphanumeric").characters).toMatchObject({ symbols: false, digits: true, length: 20 });
    expect(applyPreset(options, "pin").characters).toMatchObject({ length: 6, lowercase: false, uppercase: false, digits: true, symbols: false });
  });

  it("keep the passphrase settings chosen when switching to a passphrase", () => {
    const chosen = { ...options, passphrase: { words: 4, separator: ".", capitalize: true, digit: true } };
    expect(applyPreset(chosen, "passphrase")).toEqual({ ...chosen, mode: "passphrase" });
  });

  it("say which preset the options are, if any", () => {
    expect(presetOf(applyPreset(options, "pin"))).toBe("pin");
    expect(presetOf(applyPreset(options, "strong"))).toBe("strong");
    expect(presetOf(options)).toBeNull();
    expect(presetOf({ ...applyPreset(options, "strong"), characters: { ...applyPreset(options, "strong").characters, exclude: "%" } })).toBeNull();
  });
});
