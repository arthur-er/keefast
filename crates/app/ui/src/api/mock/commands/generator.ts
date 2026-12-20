// The mock's password generator, and its strength estimate.

import type { Commands } from "@/api/backend";
import type { GeneratedPassword, GeneratorOptions, StrengthView } from "@/bindings";
import { command, MockError } from "../command";
import type { MockContext } from "../context";

/** A strength from bits, scored as keefast-core scores it. */
function strengthOf(bits: number): StrengthView {
  return { bits: Math.round(bits), score: bits < 45 ? "weak" : bits < 64 ? "fair" : bits < 90 ? "good" : "strong" };
}

/** A rougher estimate than keefast-core's: the kinds of character used, with repeats and runs
 * counting a bit each. */
export function estimateStrength(password: string): StrengthView {
  const chars = [...password];
  const pool = [/[a-z]/, /[A-Z]/, /[0-9]/, /[^A-Za-z0-9]/].reduce((sum, kind, index) => sum + (kind.test(password) ? [26, 26, 10, 33][index]! : 0), 0);
  const bits = chars.reduce((sum, char, index) => {
    const follows = index > 0 && Math.abs(char.codePointAt(0)! - chars[index - 1]!.codePointAt(0)!) <= 1;
    return sum + (follows ? 1 : Math.log2(Math.max(pool, 1)));
  }, 0);
  return strengthOf(bits);
}

const WORDS = "amber anchor apple arrow autumn badge banjo basil beacon birch bison blanket bramble breeze cabin canyon cedar chalk cinder clover comet copper coral cosmos crane dawn delta denim dune ember fable falcon fern fiddle flint forest fossil galaxy garnet ginger glacier granite harbor hazel heron hollow indigo island ivory jasper juniper kettle lantern lemon lilac lotus maple marble meadow mesa mint moss nectar nickel nova oak oasis olive onyx orbit otter pebble pepper pine plume prairie quartz quill raven reef ripple river saffron sage sequoia shadow slate sparrow spruce summit thistle thunder tulip tundra velvet violet walnut willow zephyr".split(" ");

function generate(options: GeneratorOptions): GeneratedPassword {
  const random = (n: number) => crypto.getRandomValues(new Uint32Array(1))[0]! % n;
  if (options.mode === "passphrase") {
    const { words, separator, capitalize, digit } = options.passphrase;
    if (words < 1 || words > 40) throw new MockError("invalid", "The number of words must be between 1 and 40.");
    const digitAfter = digit ? random(words) : -1;
    // As strong as keefast's word list makes it, though the mock's list is shorter.
    return {
      password: Array.from({ length: words }, (_, i) => {
        const word = WORDS[random(WORDS.length)]!;
        return (capitalize ? word[0]!.toUpperCase() + word.slice(1) : word) + (i === digitAfter ? String(random(10)) : "");
      }).join(separator),
      strength: strengthOf(words * Math.log2(7772) + (digit ? Math.log2(10 * words) : 0)),
    };
  }
  const c = options.characters;
  const lookalikes = "0O1Il|8B6G";
  const classes = [
    [c.lowercase, "abcdefghijklmnopqrstuvwxyz"],
    [c.uppercase, "ABCDEFGHIJKLMNOPQRSTUVWXYZ"],
    [c.digits, "0123456789"],
    [c.symbols, "!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~"],
  ] as const;
  const chosen = classes
    .filter(([on]) => on)
    .map(([, chars]) => [...chars].filter((ch) => !(c.excludeLookalikes && lookalikes.includes(ch)) && !c.exclude.includes(ch)))
    .filter((chars) => chars.length > 0);
  if (chosen.length === 0) throw new MockError("invalid", "Choose at least one kind of character.");
  if (c.length < chosen.length || c.length > 256) {
    throw new MockError("invalid", `The length must be between ${chosen.length} and 256.`);
  }
  const all = chosen.flat();
  const out = chosen.map((chars) => chars[random(chars.length)]!);
  while (out.length < c.length) out.push(all[random(all.length)]!);
  for (let i = out.length - 1; i > 0; i--) {
    const j = random(i + 1);
    [out[i], out[j]] = [out[j]!, out[i]!];
  }
  return { password: out.join(""), strength: strengthOf(c.length * Math.log2(all.length)) };
}

/** The password generator commands, over the mock's shared state. */
export function generatorCommands(ctx: MockContext) {
  const { changed } = ctx;

  return {
    generatorLimits: command(() => ({ maxLength: 256, maxWords: 40, symbols: "!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~", lookalikes: "0O1Il|8B6G" })),
    setGeneratorSettings: command((settings: GeneratorOptions) => {
      ctx.state.settings.generator = structuredClone(settings);
      changed();
      return null;
    }),
    generatePassword: command((settings) => generate(settings ?? ctx.state.settings.generator)),
    rememberGenerated: command((password: string) => {
      if (password) ctx.recentPasswords = [{ password, at: Date.now() }, ...ctx.recentPasswords.filter((p) => p.password !== password)].slice(0, 10);
      return null;
    }),
    recentPasswords: command(() =>
      ctx.recentPasswords.map((p) => ({ password: p.password, secondsAgo: Math.floor((Date.now() - p.at) / 1000) })),
    ),
    forgetRecentPasswords: command(() => {
      ctx.recentPasswords = [];
      return null;
    }),
    estimateStrength: command((password) => estimateStrength(password)),
  } satisfies Partial<Commands>;
}
