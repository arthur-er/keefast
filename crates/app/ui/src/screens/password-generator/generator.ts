// The password generator's preview and controls, as plain data, shared by the generator's popover
// and General Settings' generator section so both offer the same choices over the same ranges.

import type { GeneratorLimits, GeneratorOptions } from "@/bindings";

export type Segment = { text: string; kind: "plain" | "digit" | "symbol" | "separator" };

/** The password in runs to colour as the prototype does: digits, symbols, and a passphrase's
 * separators apart from the letters. */
export function segments(password: string, options: Pick<GeneratorOptions, "mode" | "passphrase">): Segment[] {
  const out: Segment[] = [];
  const push = (text: string, kind: Segment["kind"]) => {
    const last = out[out.length - 1];
    if (last && last.kind === kind) last.text += text;
    else out.push({ text, kind });
  };
  if (options.mode === "passphrase") {
    const separator = options.passphrase.separator;
    const words = separator ? password.split(separator) : [password];
    words.forEach((word, index) => {
      if (index > 0) push(separator, "separator");
      if (word) push(word, "plain");
    });
    return out;
  }
  for (const char of password) push(char, /[0-9]/.test(char) ? "digit" : /[\p{L}]/u.test(char) ? "plain" : "symbol");
  return out;
}

/** The character classes turned on. */
export function classCount(options: GeneratorOptions): number {
  const c = options.characters;
  return [c.lowercase, c.uppercase, c.digits, c.symbols].filter(Boolean).length;
}

/** The range the slider covers: the length up to 64 (the field takes up to the maximum), or
 * the words up to 12. */
export function sliderRange(options: GeneratorOptions, limits: GeneratorLimits | undefined): { min: number; max: number } {
  if (options.mode === "passphrase") return { min: 1, max: Math.min(12, limits?.maxWords ?? 12) };
  return { min: Math.max(1, classCount(options)), max: Math.min(64, limits?.maxLength ?? 64) };
}

/** The options after turning a character class on or off: the length grows to fit every class
 * on, as each class gives at least one character. */
export function toggleClass(options: GeneratorOptions, key: "lowercase" | "uppercase" | "digits" | "symbols"): GeneratorOptions {
  const characters = { ...options.characters, [key]: !options.characters[key] };
  const next = { ...options, characters };
  const min = classCount(next);
  if (characters.length < min) characters.length = min;
  return next;
}

/** The character classes, as their chips are labelled. */
export const CLASSES = [
  ["lowercase", "a–z"],
  ["uppercase", "A–Z"],
  ["digits", "0–9"],
  ["symbols", "!@#$"],
] as const;

export type Preset = "strong" | "alphanumeric" | "pin" | "passphrase";

export const PRESETS: readonly { value: Preset; label: string; title: string }[] = [
  { value: "strong", label: "Strong", title: "20 characters of every kind" },
  { value: "alphanumeric", label: "Alphanumeric", title: "20 letters and digits, for sites that refuse symbols" },
  { value: "pin", label: "PIN", title: "6 digits" },
  { value: "passphrase", label: "Passphrase", title: "Random words, easy to type" },
];

/** `options` set as a preset says. A passphrase keeps the passphrase settings chosen. */
export function applyPreset(options: GeneratorOptions, preset: Preset): GeneratorOptions {
  const plain = { lowercase: true, uppercase: true, digits: true, excludeLookalikes: false, exclude: "" };
  switch (preset) {
    case "strong":
      return { ...options, mode: "characters", characters: { ...plain, length: 20, symbols: true } };
    case "alphanumeric":
      return { ...options, mode: "characters", characters: { ...plain, length: 20, symbols: false } };
    case "pin":
      return { ...options, mode: "characters", characters: { ...plain, length: 6, lowercase: false, uppercase: false, symbols: false } };
    case "passphrase":
      return { ...options, mode: "passphrase" };
  }
}

/** The preset `options` are, if they are one, for its chip to show it chosen. */
export function presetOf(options: GeneratorOptions): Preset | null {
  if (options.mode === "passphrase") return "passphrase";
  for (const preset of ["strong", "alphanumeric", "pin"] as const) {
    if (sameOptions(applyPreset(options, preset), options)) return preset;
  }
  return null;
}

/** Whether two sets of options make the same passwords. */
export function sameOptions(a: GeneratorOptions, b: GeneratorOptions): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

/** The separators offered as one-click chips; `␣` is a space. */
export const SEPARATORS = ["-", ".", "_", " "] as const;
