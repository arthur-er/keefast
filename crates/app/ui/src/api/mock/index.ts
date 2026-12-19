// The mock backend: every command and event of the Tauri app, over the prototype's fake Vaults,
// in memory, so the UI runs in a normal browser (`pnpm dev:mock`). Crude where the real thing
// needs the OS (file dialogs answer with made-up paths, the clipboard is the browser's), but
// every command answers in the real one's shape, emits `workspaceChanged` after changes, and
// fails the way the real one does for the cases screens show (a wrong master key, a name taken).
//
// Driving it from the console or agent-browser, for states a screen must show:
//   __keefastMock.simulate("pairing" | "access" | "access-form" | "login" | "lockUnsaved" | "quitUnsaved" | "merge" | "saveFailed"
//     | "unlocked-none" | "closed" | "dropbox-disconnected" | "sync-offline" | "sync-error" | "sync-revoked" | "unwatched"
//     | "browserError" | "browserNone" | "browserServed" | "configError" | "noTray" | "launched"
//     | "keyFileRemembered" | "closeUnsaved" | "drop-vault" | "drop-keyFile" | "drop-plugin"
//     | "updates-asked" | "update-available" | "update-manual" | "update-failed"
//     | "plugin-new" | "plugin-update" | "plugin-clash" | "plugin-key-changed" | "plugin-malformed"
//     | "plugin-keefast" | "plugin-fill" | "plugin-cancel" | "plugins-installed" | "plugins-dev-build"   (the Plugin scenes: ./plugin-store.ts)
//     | "agentHosts" | "agentPrompt" | "agentPrompt-shell" | "agentPrompt-http" | "agentPrompt-reveal"
//     | "agentPrompt-alwaysAsk" | "agentPrompt-resolve" (a Gateway's resolve of an Always ask Entry) | "agentPrompt-many"
//     | "agentPrompt-write" | "agentPrompt-create" | "agentPrompt-write-history" (a Gateway's change that drops a version)
//     | "agentPrompt-write-lost" (a change the history can't keep the replaced version of)
//     | "agentConsent" | "agentConsent-again"   (an MCP client pairing by OAuth; its code is ABCD-EFGH)
//     | "agentPairingRequest"   (Cursor on another machine asking the build server for a pairing;
//       the code keefast-agent connect printed there is W4TN-8HRC)
//     | "agentPairingRequest-stranger")   (a stranger's request, claiming Claude Code from
//       203.0.113.9, waiting ahead of that one: typing W4TN-8HRC into it is a wrong code)
//   __keefastMock.reset()
//   __keefastMock.dropFiles(["qr.png"], x, y)   (files dropped from the desktop at a point of the
//     window; dragging real files onto the page does the same. "blank.png" has no QR code in it)
// or load the page with `?mock=<same names>` (comma-separated), and `?mock=unlocked-none` to
// start with every Vault locked; `?latency=300` makes commands slow and out of order. The unlock
// password is anything but "wrong".

import type {
  AiTool,
  AiToolConnection,
  AiToolView,
  HeldBy,
  AgentActivityRecord,
  AgentHostView,
  ApiError,
  AppSettings,
  ConnectedRemoteAiTool,
  CopyTarget,
  CustomFieldView,
  EncryptionSettings,
  EntryDetail,
  EntryInput,
  EntryLink,
  EntryQuery,
  EntrySummary,
  EntryVersion,
  ErrorKind,
  GeneratedPassword,
  GeneratorOptions,
  PaletteMatch,
  PaletteMatches,
  GroupNode,
  IconView,
  LaunchInfo,
  PendingAgentConsent,
  PendingAgentPairingRequest,
  PendingAgentPrompt,
  PendingWrite,
  Location,
  LocationView,
  LoginOption,
  LoginEdits,
  LoginTarget,
  MasterKeyParts,
  Scope,
  SmartList,
  SmartListCounts,
  StrengthView,
  TotpSetup,
  View,
  WorkspaceSnapshot,
  UpdateState,
  VersionField,
  VersionRef,
} from "@/bindings";

import type { Backend, Commands, EventPayloads, Events } from "../backend";
import {
  BRAND_COLORS,
  fakeRecents,
  fakeVaults,
  type MockAgentPairing,
  type MockAttachment,
  type MockEntry,
  type MockField,
  type MockGroup,
  type MockTotp,
  type MockVault,
} from "./data";
import { onSmartList } from "@/shell/smartLists";
import { normaliseCode } from "@/screens/dialogs/logic";

import { createMockPluginStore, PLUGIN_SCENES, PluginRefusal, type PluginScene } from "./plugin-store";
import { DEFAULT_SHORTCUTS, FIXED_SHORTCUTS, holderOf, SHORTCUTS, type ShortcutName } from "@/lib/shortcuts";

import { parseQuery, type Searchable, searchEntry } from "./search";
import { isShellOrInterpreter, programName } from "./programs";
import { facetsOf, facetTemplates, formatOwned, listLabel, shortcutsOf, validateOwned } from "./plugins";

type Result<T> = { status: "ok"; data: T } | { status: "error"; error: ApiError };

class MockError extends Error {
  constructor(
    readonly kind: ErrorKind,
    message: string,
    readonly detail: string | null = null,
  ) {
    super(message);
  }
}

/** What a master key typed is made of: the Key file alone when the password is empty. */
const keyParts = (key: { password: string; keyFile: string | null }): MasterKeyParts =>
  key.keyFile === null ? "password" : key.password ? "passwordAndKeyFile" : "keyFile";

/** The tools Connect writes the config of, as a Linux desktop has them (Connect). */
const AI_TOOLS: Omit<AiToolView, "connection">[] = [
  { tool: "claudeCode", name: "Claude Code", configPath: "/home/you/.claude.json", shellNotGiven: null },
  { tool: "codex", name: "Codex", configPath: "/home/you/.codex/config.toml", shellNotGiven: null },
  { tool: "cursor", name: "Cursor", configPath: "/home/you/.cursor/mcp.json", shellNotGiven: "Cursor has no setting that gives its agent's terminal a variable: its agent inherits Cursor's own environment." },
  { tool: "vsCode", name: "VS Code", configPath: "/home/you/.copilot/mcp-config.json", shellNotGiven: "VS Code's MCP config can't give its agent's terminal a variable, and its terminal settings would give the token to every terminal you open." },
  { tool: "geminiCli", name: "Gemini CLI", configPath: "/home/you/.gemini/settings.json", shellNotGiven: "Gemini CLI removes variables named like *TOKEN* from the environment of the shell commands it runs, and reads only the first .env file it finds." },
  { tool: "claudeDesktop", name: "Claude Desktop", configPath: "/home/you/.config/Claude/claude_desktop_config.json", shellNotGiven: "Claude Desktop doesn't run shell commands on this computer." },
];

/** Where a tool's shell gets its token from, for the tools whose shell gets it. */
const SHELL_FILES: Partial<Record<AiTool, string>> = {
  claudeCode: "/home/you/.claude/settings.json",
  codex: "/home/you/.codex/config.toml",
};

const notFound = () => new MockError("notFound", "That Entry or Group no longer exists.");

/**
 * How long a command takes, in ms: a little, as IPC has, so loading states show. `?latency=300`
 * makes each command take up to that long, in any order, to shake out races with the backend.
 */
const latency = (() => {
  const asked = typeof window === "undefined" ? null : new URLSearchParams(window.location.search).get("latency");
  const most = asked ? Number(asked) : NaN;
  return Number.isFinite(most) && most > 0 ? () => Math.random() * most : () => 8;
})();

/** A command that answers like the generated ones: never throws, resolves to a Result. */
function command<Args extends unknown[], T>(
  run: (...args: Args) => T | Promise<T>,
): (...args: Args) => Promise<Result<T>> {
  return async (...args) => {
    await new Promise((resolve) => setTimeout(resolve, latency()));
    try {
      return { status: "ok", data: await run(...args) };
    } catch (error) {
      if (error instanceof MockError) {
        return { status: "error", error: { kind: error.kind, message: error.message, detail: error.detail } };
      }
      if (error instanceof PluginRefusal) {
        return { status: "error", error: { kind: "invalid", message: error.message, detail: error.detail } };
      }
      throw error;
    }
  };
}

const now = () => Math.floor(Date.now() / 1000);

/** A stand-in favicon: the prototype's tinted monogram tile. */
function monogram(entry: MockEntry): string | null {
  if (!entry.url) return null;
  const color = BRAND_COLORS[entry.brand] ?? "#3a3d45";
  const letter = (entry.title.trim()[0] ?? "?").toUpperCase().replace(/[<&>"]/g, "");
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32" rx="7" fill="${color}"/><text x="16" y="21.5" font-family="Inter,system-ui,sans-serif" font-size="15" font-weight="600" fill="#fff" text-anchor="middle">${letter}</text></svg>`;
  return `data:image/svg+xml,${encodeURIComponent(svg)}`;
}

/** A TOTP code that changes every period, as a real one does (not RFC 6238). */
function totpCode(totp: MockTotp, at = Date.now() / 1000) {
  const step = (counter: number) => {
    let hash = 2166136261;
    for (const char of `${totp.secret}:${counter}`) {
      hash = Math.imul(hash ^ char.charCodeAt(0), 16777619) >>> 0;
    }
    return String(hash % 10 ** totp.digits).padStart(totp.digits, "0");
  };
  const counter = Math.floor(at / totp.period);
  return { code: step(counter), next: step(counter + 1), remaining: totp.period - (Math.floor(at) % totp.period), period: totp.period };
}

/** A strength from bits, scored as keefast-core scores it. */
function strengthOf(bits: number): StrengthView {
  return { bits: Math.round(bits), score: bits < 45 ? "weak" : bits < 64 ? "fair" : bits < 90 ? "good" : "strong" };
}

/** A rougher estimate than keefast-core's: the kinds of character used, with repeats and runs
 * counting a bit each. */
function estimateStrength(password: string): StrengthView {
  const chars = [...password];
  const pool = [/[a-z]/, /[A-Z]/, /[0-9]/, /[^A-Za-z0-9]/].reduce((sum, kind, index) => sum + (kind.test(password) ? [26, 26, 10, 33][index]! : 0), 0);
  const bits = chars.reduce((sum, char, index) => {
    const follows = index > 0 && Math.abs(char.codePointAt(0)! - chars[index - 1]!.codePointAt(0)!) <= 1;
    return sum + (follows ? 1 : Math.log2(Math.max(pool, 1)));
  }, 0);
  return strengthOf(bits);
}

function locationView(location: Location, keyFile: string | null = null): LocationView {
  const name = location.path.split("/").pop()!.replace(/\.[^.]+$/, "");
  return {
    ...location,
    name,
    description: location.provider === "dropbox" ? `Dropbox: ${location.path}` : location.path,
    keyFile,
  };
}

/** The prototype's Dropbox: folders, and files with when they changed and their size. */
const today = (time: string) => `${new Date().toISOString().slice(0, 11)}${time}Z`;
const yesterday = (time: string) => `${new Date(Date.now() - 86_400_000).toISOString().slice(0, 11)}${time}Z`;
const DROPBOX_TREE: Record<string, [name: string, modified?: string, size?: number][]> = {
  "": [["Apps"], ["Documents"], ["Photos"], ["Shared"], ["Old-2019.kdbx", "2019-03-12T10:20:00Z", 65_536]],
  "/apps": [["keefast"], ["Obsidian"]],
  "/apps/keefast": [
    ["Archive"], ["Backups"], ["Shared with Ana"],
    ["Family.kdbx", yesterday("21:40:00"), 98_304],
    ["Old-laptop.kdbx", "2025-02-14T08:00:00Z", 58_368],
    ["Travel.kdbx", "2026-08-03T08:00:00Z", 24_576],
    ["Work.kdbx", today("09:12:00"), 217_088],
  ],
  "/apps/keefast/archive": [["Personal-2023.kdbx", "2023-12-31T18:00:00Z", 72_704]],
  "/apps/keefast/backups": [["Work-2026-09.kdbx", "2026-09-30T18:00:00Z", 212_992], ["Work-2026-08.kdbx", "2026-08-31T18:00:00Z", 205_824]],
  "/apps/keefast/shared with ana": [],
  "/apps/obsidian": [],
  "/documents": [["Taxes"], ["Household.kdbx", "2026-06-02T08:00:00Z", 38_912], ["Taxes 2025.pdf", "2026-04-10T08:00:00Z", 412_000]],
  "/documents/taxes": [],
  "/photos": [],
  "/shared": [["Team.kdbx", today("08:03:00"), 143_360]],
};

const DEFAULT_ENCRYPTION: EncryptionSettings = {
  cipher: "aes256",
  kdf: { kind: "argon2id", memoryKib: 65536, iterations: 5, parallelism: 4 },
};

const DEFAULT_GENERATOR: GeneratorOptions = {
  mode: "characters",
  characters: { length: 20, lowercase: true, uppercase: true, digits: true, symbols: true, excludeLookalikes: false, exclude: "" },
  passphrase: { words: 6, separator: "-", capitalize: false, digit: false },
};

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

/** Where browser integration stands, as `get_settings` says it, by how registering went. */
const BROWSER_STATUS: Record<MockState["browserHosts"], AppSettings["browser"]> = {
  ok: { enabled: true, message: "Set up for Chrome, Brave", error: false, browsers: ["Chrome", "Brave"] },
  failed: {
    enabled: true,
    message: "Browser integration could not be set up: Permission denied (os error 13)",
    error: true,
    browsers: [],
  },
  none: { enabled: true, message: "No supported browser found (Chrome, Chromium, Brave, Edge, Vivaldi, Opera, Firefox, LibreWolf, Floorp, Zen).", error: false, browsers: [] },
  served: { enabled: true, message: "Another keefast is already serving the browser.", error: true, browsers: [] },
};

interface MockState {
  vaults: MockVault[];
  recents: Location[];
  view: View;
  revision: number;
  settings: Omit<AppSettings, "browser" | "configError" | "trayAvailable"> & { browserIntegration: boolean };
  pendingLock: { vault: number; canCancel: boolean; closing: boolean } | null;
  /** The Key file that last unlocked each Vault file, by its path, while remembering is on. */
  keyFiles: Map<string, string>;
  /** Whether the user asked to quit and keefast waits on unsaved changes. A browser tab can't
   * quit, so once nothing is unsaved the mock just stops waiting. */
  quitAsked: boolean;
  pendingPairing: { id: number; vault: number } | null;
  pendingAccess: { id: number; site: string; formSite: string | null; entries: [number, string][]; asked: number } | null;
  pendingLogin: {
    id: number;
    site: string;
    username: string;
    password: string;
    entries: [number, string][];
    asked: number;
  } | null;
  clipboardClearsAt: number | null;
  dropboxAccount: { name: string; email: string } | null;
  /** Connecting Dropbox "in the browser": stops it as cancelled. */
  dropboxConnecting: (() => void) | null;
  /** When each Dropbox Vault last synced, in seconds since 1970; a while ago until it syncs here. */
  syncedAt: Map<number, number>;
  /** Vaults' encryption, once changed from the default. */
  encryption: Map<number, EncryptionSettings>;
  /** How registering the browsers' native host went, while browser integration is on. */
  browserHosts: "ok" | "failed" | "none" | "served";
  /** Why the app config couldn't be read or saved. */
  configError: string | null;
  /** Whether the desktop "has a Tray": without one, closing to the Tray minimizes. */
  trayAvailable: boolean;
  /** What the "command line" asked to open: keefast's own launch, then later ones (ADR 0013). */
  launch: LaunchInfo;
  /** Whether keefast is "registered with the OS" to start on boot. */
  startOnBoot: boolean;
  /** The Agent hosts this desktop is "an Approver for", and their prompts, oldest first. */
  agentHosts: AgentHostView[];
  agentPrompts: (Omit<PendingAgentPrompt, "more">)[];
  agentConsents: (Omit<PendingAgentConsent, "more">)[];
  /** As the host holds them: with the code only their requester was told, and the wrong codes
   * typed so far, neither of which an Approver is sent. */
  agentPairingRequests: (Omit<PendingAgentPairingRequest, "more"> & { code: string; wrongCodes: number })[];
  /** The pairing requests this desktop made to connect a tool to a host, until answered: how to
   * settle each one's wait. */
  requested: Map<string, { tool: AiTool; hostName: string; settle: (approved: string | null) => void }>;
  updates: UpdateState;
  /** The version the mock's update endpoint offers, if any. */
  release: string | null;
  /** The AI tools whose MCP config "holds" a keefast server (Connect): the Vault and pairing its
   * token was made for. Nothing is written anywhere. */
  aiTools: Map<AiTool, { vault: number; pairing: string }>;
  nextId: number;
}

function initialState(): MockState {
  return {
    vaults: fakeVaults(),
    recents: [...fakeRecents],
    view: { scope: { kind: "vault", vault: 0 }, entry: { vault: 0, entry: "e1" } },
    revision: 0,
    settings: {
      theme: "system",
      idleLockSeconds: 15 * 60,
      lockOnOsLock: true,
      clipboardClearSeconds: 30,
      autosave: true,
      browserIntegration: true,
      downloadFavicons: true,
      generator: structuredClone(DEFAULT_GENERATOR),
      paneWidths: { sidebar: 232, entryList: 360 },
      collapsedGroups: [],
      entryList: { sort: "title", reversed: false, grouped: true },
      shortcuts: {},
      closeToTray: false,
      checkForUpdates: null,
      rememberKeyFiles: true,
    },
    pendingLock: null,
    keyFiles: new Map(),
    quitAsked: false,
    pendingPairing: null,
    pendingAccess: null,
    pendingLogin: null,
    clipboardClearsAt: null,
    dropboxAccount: { name: "Arthur Rezende", email: "arthur-er@protonmail.com" },
    dropboxConnecting: null,
    syncedAt: new Map(),
    encryption: new Map(),
    browserHosts: "ok",
    configError: null,
    trayAvailable: true,
    launch: { vaultFile: null, keyFile: null, number: 0 },
    agentHosts: [],
    agentPrompts: [],
    agentConsents: [],
    agentPairingRequests: [],
    requested: new Map(),
    startOnBoot: false,
    updates: { currentVersion: "0.1.0", installsUpdates: true, status: { kind: "unchecked" } },
    release: null,
    aiTools: new Map(),
    nextId: 100,
  };
}

function mockRelease(version: string) {
  return { version, releasePage: `https://github.com/arthur-er/keefast/releases/tag/v${version}` };
}

/** Who the mock's browser requests come from: the Pairing's name. */
const MOCK_BROWSER = "Chrome on my laptop";

/** When the mock started, in seconds since 1970. */
const MOCK_START = Date.now() / 1000;

/** A host as keefast keeps it in an Entry's allowed hosts, roughly: lower case, without a scheme,
 * path or trailing dot; `null` when it isn't one or has a port. */
function mockHost(given: string): string | null {
  let host = given.trim().toLowerCase();
  const scheme = host.indexOf("://");
  if (scheme >= 0) host = host.slice(scheme + 3).split(/[/?#]/)[0]!;
  host = host.replace(/\.$/, "");
  const wildcard = host.startsWith("*.");
  const rest = wildcard ? host.slice(2) : host;
  if (/^\[[0-9a-f:.]+\]$/.test(rest) && !wildcard) return host;
  if (!/^[a-z0-9_-]+(\.[a-z0-9_-]+)*$/.test(rest)) return null;
  if (wildcard && !rest.includes(".")) return null;
  return host;
}

/** The scenes `?mock=` and `__keefastMock.simulate` set up. */
export type MockScene =
  | "pairing"
  | "access"
  | "access-form"
  | "login"
  | "lockUnsaved"
  | "quitUnsaved"
  | "merge"
  | "saveFailed"
  | "unlocked-none"
  | "closed"
  | "dropbox-disconnected"
  | "sync-offline"
  | "sync-error"
  | "sync-revoked"
  | "unwatched"
  | "browserError"
  | "browserNone"
  | "browserServed"
  | "configError"
  | "noTray"
  | "launched"
  | "keyFileRemembered"
  | "closeUnsaved"
  | "drop-vault"
  | "drop-keyFile"
  | "drop-plugin"
  | "agentHosts"
  | "agentPrompt"
  | "agentPrompt-shell"
  | "agentPrompt-http"
  | "agentPrompt-reveal"
  | "agentPrompt-alwaysAsk"
  | "agentPrompt-write"
  | "agentPrompt-create"
  | "agentPrompt-write-history"
  | "agentPrompt-write-lost"
  | "agentPrompt-resolve"
  | "agentPrompt-many"
  | "agentConsent"
  | "agentConsent-again"
  | "agentPairingRequest"
  | "agentPairingRequest-stranger"
  | "agentDecisions-old"
  | "updates-asked"
  | "update-available"
  | "update-manual"
  | "update-failed"
  | PluginScene;

/** A made-up QR code for the mock's TOTPs: finder patterns in three corners, and modules picked
 * from the secret, so each Entry's looks its own. Not a code a phone can read. */
function mockQr(secret: string): { size: number; path: string } {
  const size = 29;
  let seed = [...secret].reduce((hash, char) => (hash * 31 + char.charCodeAt(0)) >>> 0, 7);
  const random = () => ((seed = (seed * 1103515245 + 12345) >>> 0) >>> 16) & 1;
  const finder = (x: number, y: number) => {
    for (const [cx, cy] of [[0, 0], [size - 7, 0], [0, size - 7]] as const) {
      const dx = x - cx, dy = y - cy;
      if (dx >= 0 && dx < 7 && dy >= 0 && dy < 7) {
        return dx === 0 || dx === 6 || dy === 0 || dy === 6 || (dx >= 2 && dx <= 4 && dy >= 2 && dy <= 4);
      }
      if (dx >= -1 && dx <= 7 && dy >= -1 && dy <= 7) return false;
    }
    return null;
  };
  let path = "";
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      const fixed = finder(x, y);
      if (fixed ?? random() === 1) path += `M${x} ${y}h1v1h-1z`;
    }
  }
  return { size, path };
}

/** The code the mock's consent pages show. */
export const MOCK_CONSENT_CODE = "ABCDEFGH";

export function createMockBackend(): Backend & {
  simulate(scene: MockScene): void;
  reset(): void;
  dropFiles(names: string[], x: number, y: number): void;
} {
  let state = initialState();
  let plugins = createMockPluginStore(changed);
  const listeners = new Map<keyof EventPayloads, Set<(event: { payload: never }) => void>>();

  function emit<Name extends keyof EventPayloads>(name: Name, payload: EventPayloads[Name]) {
    for (const listener of listeners.get(name) ?? []) {
      (listener as (event: { payload: EventPayloads[Name] }) => void)({ payload });
    }
  }

  /** After every change: a new revision, as the real backend's `update`. */
  function changed() {
    state.revision += 1;
    emit("workspaceChanged", { revision: state.revision });
  }

  function vault(id: number, unlocked = true): MockVault {
    const found = state.vaults.find((v) => v.id === id);
    if (!found || (unlocked && found.locked)) {
      throw new MockError("notFound", "That Vault is no longer open.");
    }
    return found;
  }

  function entryOf(vaultId: number, entryId: string): [MockVault, MockEntry] {
    const v = vault(vaultId);
    const e = v.entries.find((x) => x.id === entryId);
    if (!e) throw notFound();
    return [v, e];
  }

  function group(v: MockVault, id: string): MockGroup {
    const g = v.groups.find((x) => x.id === id);
    if (!g) throw notFound();
    return g;
  }

  function inBin(v: MockVault, groupId: string): boolean {
    for (let g: MockGroup | undefined = group(v, groupId); g; g = v.groups.find((x) => x.id === g!.parent)) {
      if (g.id === v.recycleBin) return true;
    }
    return false;
  }

  function descendants(v: MockVault, groupId: string): Set<string> {
    const out = new Set([groupId]);
    let grew = true;
    while (grew) {
      grew = false;
      for (const g of v.groups) {
        if (g.parent && out.has(g.parent) && !out.has(g.id)) {
          out.add(g.id);
          grew = true;
        }
      }
    }
    return out;
  }

  /** Moves an Entry, remembering where it was as KDBX 4.1's `PreviousParentGroup` does. */
  function moveTo(e: MockEntry, to: string) {
    e.previousGroup = e.group;
    e.group = to;
  }

  /** Deletes an Entry: to the Recycle Bin, or for good when it is in it or there is none. */
  function removeEntry(v: MockVault, e: MockEntry) {
    if (v.recycleBin && v.recycleBinEnabled && !inBin(v, e.group)) moveTo(e, v.recycleBin);
    else v.entries = v.entries.filter((x) => x !== e);
    if (state.view.entry?.entry === e.id) state.view = { ...state.view, entry: null };
  }

  /** Moves an Entry out of the Recycle Bin, to the Group it was deleted from when that is still
   * outside it, or the Vault's top Group, as the real backend does; returns where. */
  function restoreEntryIn(v: MockVault, e: MockEntry): string {
    if (!inBin(v, e.group)) throw new MockError("invalid", "The Entry is no longer in the Recycle Bin.");
    const top = v.groups.find((g) => g.parent === null)!.id;
    const back =
      e.group === v.recycleBin && e.previousGroup && v.groups.some((g) => g.id === e.previousGroup) && !inBin(v, e.previousGroup)
        ? e.previousGroup
        : top;
    moveTo(e, back);
    return back;
  }

  /** Runs `change` on each Entry, as one edit of each Vault it changed; those it can't find, or
   * that `change` turns down, are skipped. */
  function eachEntry(
    keys: { vault: number; entry: string }[],
    change: (v: MockVault, e: MockEntry) => boolean,
  ): { done: { vault: number; entry: string }[]; skipped: { vault: number; entry: string }[] } {
    const done: { vault: number; entry: string }[] = [];
    const skipped: { vault: number; entry: string }[] = [];
    const touched = new Set<MockVault>();
    for (const key of keys) {
      const v = state.vaults.find((x) => x.id === key.vault && !x.locked);
      const e = v?.entries.find((x) => x.id === key.entry);
      let ok = false;
      try {
        ok = !!v && !!e && change(v, e);
      } catch {
        ok = false;
      }
      if (ok && v) {
        done.push(key);
        touched.add(v);
      } else skipped.push(key);
    }
    touched.forEach((v) => edited(v));
    return { done, skipped };
  }

  /** An edit: marks the Vault unsaved, then saves it shortly with autosave on, as the app does. */
  function edited(v: MockVault) {
    v.unsaved = true;
    changed();
    if (state.settings.autosave) save(v);
  }

  function save(v: MockVault) {
    v.saving = true;
    if (v.sync) v.sync = "syncing";
    setTimeout(() => {
      v.saving = false;
      v.unsaved = false;
      v.saveFailed = false;
      if (v.sync) {
        v.sync = "synced";
        state.syncedAt.set(v.id, Date.now() / 1000);
      }
      if (state.pendingLock?.vault === v.id) {
        const closing = state.pendingLock.closing;
        state.pendingLock = null;
        if (closing) close(v);
        else v.locked = true;
      }
      if (!state.vaults.some((other) => !other.locked && (other.unsaved || other.saving))) state.quitAsked = false;
      changed();
    }, 400);
  }

  function snapshotVersion(e: MockEntry): MockEntry["history"][number] {
    return {
      modified: e.modified,
      title: e.title,
      username: e.username,
      password: e.password,
      url: e.url,
      notes: e.notes,
      tags: [...e.tags],
      color: e.color,
      fields: structuredClone(e.fields),
      totp: e.totp && { ...e.totp },
      attachments: e.attachments.map((a) => a.name),
      icon: structuredClone(e.icon),
      expires: e.expires,
    };
  }

  function keepHistory(e: MockEntry) {
    e.history.push(snapshotVersion(e));
    e.modified = now();
  }

  function icon(v: MockVault, e: MockEntry): IconView {
    if (e.icon.kind === "custom") {
      const id = e.icon.id;
      const custom = v.customIcons.find((c) => c.id === id);
      if (custom) return { kind: "custom", id, url: custom.png };
      return { kind: "standard", number: 0 };
    }
    return e.icon;
  }

  function summary(v: MockVault, e: MockEntry): EntrySummary {
    return {
      vault: v.id,
      id: e.id,
      title: e.title.trim() || "(untitled)",
      username: e.username,
      label: null,
      url: e.url,
      tags: e.tags,
      color: e.color,
      icon: icon(v, e),
      faviconUrl: state.settings.downloadFavicons ? monogram(e) : null,
      expires: e.expires,
      expired: e.expires !== null && e.expires <= now(),
      created: e.created,
      modified: e.modified,
      hasPassword: e.password !== "",
      hasTotp: e.totp !== null,
      attachmentCount: e.attachments.length,
      group: e.group,
      groupName: group(v, e.group).name,
      vaultName: v.name,
      inRecycleBin: inBin(v, e.group),
      hits: null,
    };
  }

  /** What the search looks at of an Entry. */
  function searchable(v: MockVault, e: MockEntry): Searchable {
    return { ...e, hasTotp: e.totp !== null, expired: e.expires !== null && e.expires <= now(), group: group(v, e.group).name };
  }

  /** The summary with the subtitle a Plugin derives when the Entry has no username. */
  async function labelled(s: EntrySummary, e: MockEntry): Promise<EntrySummary> {
    return s.username !== "" ? s : { ...s, label: await listLabel(e.fields, plugins.runs) };
  }

  function fieldViews(fields: MockEntry["fields"]): CustomFieldView[] {
    return fields.map((f) => ({
      name: f.name,
      protected: f.protected,
      value: f.protected ? null : f.value,
      isEmpty: f.value === "",
      // The mock keeps TOTP apart from the fields (`MockEntry.totp`), so none holds it.
      totpStorage: false,
    }));
  }

  function groupPath(v: MockVault, groupId: string): string[] {
    const path: string[] = [];
    for (let g: MockGroup | undefined = group(v, groupId); g; g = v.groups.find((x) => x.id === g!.parent)) {
      path.unshift(g.name);
    }
    return path;
  }

  function groupIcon(g: MockGroup): IconView {
    return { kind: "standard", number: g.icon ?? 48 };
  }

  function groupNode(v: MockVault, g: MockGroup, bin: boolean): GroupNode {
    const isBin = g.id === v.recycleBin;
    const below = descendants(v, g.id);
    return {
      id: g.id,
      name: g.name,
      icon: groupIcon(g),
      entryCount: v.entries.filter((e) => e.group === g.id).length,
      totalEntries: v.entries.filter((e) => below.has(e.group)).length,
      isRecycleBin: isBin,
      inRecycleBin: bin || isBin,
      isBrowserGroup: v.browserGroup === g.id,
      children: v.groups.filter((c) => c.parent === g.id).map((c) => groupNode(v, c, bin || isBin)),
    };
  }

  function readable(): MockVault[] {
    return state.vaults.filter((v) => !v.locked && state.pendingLock?.vault !== v.id);
  }

  function onList(list: SmartList, e: MockEntry): boolean {
    const expired = e.expires !== null && e.expires <= now();
    return onSmartList(list, { hasTotp: e.totp !== null, modified: e.modified, expired }, now());
  }

  function smartListCounts(v: MockVault): SmartListCounts {
    const count = (list: SmartList) => (v.locked ? 0 : v.entries.filter((e) => !inBin(v, e.group) && onList(list, e)).length);
    return { withTotp: count("withTotp"), recentlyModified: count("recentlyModified"), expired: count("expired") };
  }

  function scoped(scope: Scope): [MockVault, MockEntry][] {
    const outsideBin = (v: MockVault) =>
      v.entries.filter((e) => !inBin(v, e.group)).map((e) => [v, e] as [MockVault, MockEntry]);
    switch (scope.kind) {
      case "allVaults":
        return readable().flatMap(outsideBin);
      case "vault":
        return readable()
          .filter((v) => v.id === scope.vault)
          .flatMap(outsideBin);
      case "group":
        return readable()
          .filter((v) => v.id === scope.vault)
          .flatMap((v) => {
            const below = descendants(v, scope.group);
            return v.entries.filter((e) => below.has(e.group)).map((e) => [v, e] as [MockVault, MockEntry]);
          });
      case "smartList":
        return readable()
          .filter((v) => v.id === scope.vault)
          .flatMap(outsideBin)
          .filter(([, e]) => onList(scope.list, e));
      case "tag":
        return readable().flatMap(outsideBin).filter(([, e]) => e.tags.includes(scope.tag));
      case "color":
        return readable().flatMap(outsideBin).filter(([, e]) => e.color === scope.color);
    }
  }

  /** Each word in `name` as typed, scored about as the backend scores a title. */
  function nameMatch(name: string, words: string[]): PaletteMatch | null {
    const lower = name.toLowerCase();
    let score = 0;
    const positions: number[] = [];
    for (const word of words) {
      const at = lower.indexOf(word);
      if (at < 0) return null;
      score += at === 0 ? 33 : /[\p{L}\p{N}]/u.test(lower[at - 1]!) ? 31 : 32;
      for (let i = at; i < at + word.length; i++) positions.push(i);
    }
    return { score, positions: [...new Set(positions)].sort((a, b) => a - b) };
  }

  function sortKey(e: MockEntry, sort: EntryQuery["sort"]): string | number {
    switch (sort) {
      case "title":
        return e.title.toLowerCase() || "￿";
      case "username":
        return e.username.toLowerCase() || "￿";
      case "url":
        return e.url.toLowerCase() || "￿";
      case "created":
        return -e.created;
      case "modified":
        return -e.modified;
    }
  }

  /** The Entries of the readable Vaults for `site`, with `username` if given, as the backend
   * finds the Entries a request is about. */
  function entriesFor(site: string, username?: string): [number, string][] {
    return readable().flatMap((v) =>
      v.entries
        .filter((e) => !inBin(v, e.group) && siteOf(e.url) === site && (username === undefined || e.username === username))
        .map((e): [number, string] => [v.id, e.id]),
    );
  }

  function siteOf(url: string): string {
    try {
      return new URL(url).host;
    } catch {
      return "";
    }
  }

  function loginOptions(login: NonNullable<MockState["pendingLogin"]>): LoginOption[] {
    const options: LoginOption[] = [];
    const updates = login.entries.flatMap(([vaultId, entryId]) => {
      const v = readable().find((x) => x.id === vaultId);
      const e = v?.entries.find((x) => x.id === entryId);
      return v && e ? [{ v, e }] : [];
    });
    if (updates.length > 0) options.push({ target: null, label: "Update an existing Entry", detail: null, icon: null, depth: 0 });
    for (const { v, e } of updates) {
      options.push({
        target: { kind: "update", vault: v.id, entry: e.id },
        label: `${e.title || "(untitled)"} · ${e.username}`,
        detail: v.name,
        icon: null,
        depth: 1,
      });
    }
    options.push({ target: null, label: "Save as a new Entry in", detail: null, icon: null, depth: 0 });
    for (const v of readable()) {
      const root = v.groups.find((g) => g.parent === null)!;
      options.push({ target: { kind: "newEntry", vault: v.id, group: root.id }, label: v.name, detail: null, icon: null, depth: 1 });
      if (!v.browserGroup) {
        options.push({ target: { kind: "newEntry", vault: v.id, group: null }, label: "Browser (new Group)", detail: "Browser group", icon: null, depth: 2 });
      }
      const walk = (parent: string, depth: number) => {
        for (const g of v.groups.filter((x) => x.parent === parent)) {
          if (inBin(v, g.id)) continue;
          options.push({
            target: { kind: "newEntry", vault: v.id, group: g.id },
            label: g.name,
            detail: v.browserGroup === g.id ? "Browser group" : null,
            icon: groupIcon(g),
            depth,
          });
          walk(g.id, depth + 1);
        }
      };
      walk(root.id, 2);
    }
    return options;
  }

  function snapshot(): WorkspaceSnapshot {
    const tags = new Set<string>();
    for (const v of readable()) for (const e of v.entries) if (!inBin(v, e.group)) e.tags.forEach((t) => tags.add(t));
    const locked = state.vaults.filter((v) => v.locked);
    const shown = state.view.scope.kind === "vault" || state.view.scope.kind === "group" ? state.view.scope.vault : null;
    const login = state.pendingLogin;
    return {
      revision: state.revision,
      vaults: state.vaults.map((v) => {
        const locking = state.pendingLock?.vault === v.id;
        const hidden = v.locked || locking;
        return {
          id: v.id,
          name: v.name,
          location: locationView(v.location, state.keyFiles.get(v.location.path) ?? null),
          state: v.locked ? "locked" : locking ? "locking" : "unlocked",
          unsavedChanges: !v.locked && v.unsaved,
          saving: !v.locked && v.saving,
          saveFailed: !v.locked && v.saveFailed,
          syncStatus: v.locked ? null : v.sync,
          lastSynced: v.locked || v.sync === null ? null : (state.syncedAt.get(v.id) ?? MOCK_START - 2 * 60),
          trouble: v.locked ? null : (v.trouble ?? null),
          unwatched: v.locked ? null : (v.unwatched ?? null),
          entryCount: hidden ? 0 : v.entries.length,
          rootGroup: hidden ? null : v.groups.find((g) => g.parent === null)!.id,
          recycleBin: hidden ? null : v.recycleBin,
          browserGroup: hidden ? null : v.browserGroup,
          smartLists: hidden ? { withTotp: 0, recentlyModified: 0, expired: 0 } : smartListCounts(v),
          tagColors: hidden ? [] : Object.entries(v.tagColors ?? {}).map(([tag, color]) => ({ tag, color })),
        };
      }),
      view: state.view,
      saveStatus: state.vaults.some((v) => !v.locked && v.saving)
        ? "saving"
        : state.vaults.some((v) => !v.locked && v.saveFailed)
          ? "failed"
          : state.vaults.some((v) => !v.locked && v.unsaved)
            ? "unsaved"
            : "saved",
      vaultToUnlock: locked.find((v) => v.id === shown)?.id ?? locked[0]?.id ?? null,
      recentVaults: state.recents.map((recent) => locationView(recent, state.keyFiles.get(recent.path) ?? null)),
      tags: [...tags].sort((a, b) => a.localeCompare(b, undefined, { sensitivity: "base" })),
      pendingLock: state.pendingLock && {
        vault: state.pendingLock.vault,
        vaultName: vault(state.pendingLock.vault, false).name,
        canCancel: state.pendingLock.canCancel,
        closing: state.pendingLock.closing,
      },
      pendingQuit: (() => {
        const unsaved = state.vaults.filter((v) => !v.locked && v.unsaved && !v.saving);
        return state.quitAsked && unsaved.length > 0 ? { vaults: unsaved.map((v) => ({ vault: v.id, vaultName: v.name })) } : null;
      })(),
      pendingPairing: state.pendingPairing && {
        id: state.pendingPairing.id,
        vault: state.pendingPairing.vault,
        vaultName: vault(state.pendingPairing.vault, false).name,
      },
      pendingAccess: state.pendingAccess && {
        id: state.pendingAccess.id,
        site: state.pendingAccess.site,
        origin: `https://${state.pendingAccess.site}`,
        formSite: state.pendingAccess.formSite,
        formOrigin: state.pendingAccess.formSite && `https://${state.pendingAccess.formSite}`,
        pairings: [MOCK_BROWSER],
        asked: state.pendingAccess.asked,
        entries: state.pendingAccess.entries.flatMap(([vaultId, entryId]) => {
          const v = state.vaults.find((x) => x.id === vaultId);
          const e = v?.entries.find((x) => x.id === entryId);
          return v && e ? [{ vault: v.id, entry: e.id, title: e.title, username: e.username, vaultName: v.name }] : [];
        }),
      },
      pendingLogin: login && {
        id: login.id,
        site: login.site,
        username: login.username,
        pairings: [MOCK_BROWSER],
        asked: login.asked,
        options: loginOptions(login),
        // As the backend: update the Entry it matched, else a new Entry in the Browser group.
        suggested: login.entries[0]
          ? { kind: "update", vault: login.entries[0][0], entry: login.entries[0][1] }
          : { kind: "newEntry", vault: readable()[0]?.id ?? 0, group: readable()[0]?.browserGroup ?? null },
      },
      pendingAgentPrompt: state.agentPrompts[0] ? { ...state.agentPrompts[0], more: state.agentPrompts.length - 1 } : null,
      pendingAgentConsent: state.agentConsents[0] ? { ...state.agentConsents[0], more: state.agentConsents.length - 1 } : null,
      pendingAgentPairingRequest: frontPairingRequest(),
      clipboardClearsIn: state.clipboardClearsAt === null ? null : Math.max(0, state.clipboardClearsAt - Date.now() / 1000),
      dropboxAvailable: true,
      configError: state.configError,
    };
  }

  function fieldsFrom(input: EntryInput, current: MockEntry | null): Partial<MockEntry> {
    const fields = input.customFields.map((f) => {
      const kept = f.original !== null ? current?.fields[f.original] : undefined;
      if (f.value === null && f.original !== null && !kept) throw notFound();
      if (!f.name.trim()) throw new MockError("invalid", "Give every custom field a name.");
      return { name: f.name.trim(), value: f.value ?? kept?.value ?? "", protected: f.protected };
    });
    const names = fields.map((f) => f.name);
    if (new Set(names).size !== names.length || names.some((n) => ["Title", "UserName", "Password", "URL", "Notes"].includes(n))) {
      throw new MockError(
        "invalid",
        "Each field needs a name of its own, other than Title, UserName, Password, URL or Notes.",
      );
    }
    let expires: number | null = null;
    if (input.expires !== null) {
      const parsed = /^\d{4}-\d{2}-\d{2}$/.test(input.expires.trim()) ? Date.parse(`${input.expires.trim()}T00:00:00Z`) : NaN;
      if (Number.isNaN(parsed)) throw new MockError("invalid", "Type the expiry date as YYYY-MM-DD, such as 2027-01-31.");
      expires = parsed / 1000;
    }
    return {
      title: input.title,
      username: input.username,
      password: input.password ?? current?.password ?? "",
      url: input.url,
      notes: input.notes,
      fields,
      tags: input.tags.flatMap((t) => t.split(/[,;]/)).map((t) => t.trim()).filter(Boolean),
      color: input.color,
      icon: input.icon,
      expires,
    };
  }

  function requireName(name: string) {
    if (!name.trim()) throw new MockError("invalid", "Give this browser a name.");
  }

  /** Closes a Vault: forgotten until opened again, its Vault file first among the recent ones. */
  function close(v: MockVault) {
    state.vaults = state.vaults.filter((other) => other.id !== v.id);
    state.recents = [v.location, ...state.recents.filter((r) => r.path !== v.location.path)];
    const scope = state.view.scope;
    if ((scope.kind === "vault" || scope.kind === "group") && scope.vault === v.id) {
      state.view = { scope: { kind: "allVaults" }, entry: null };
    }
  }

  function lockVaults(ids: number[], canCancel: boolean, closing = false) {
    for (const id of ids) {
      const v = vault(id);
      if (v.unsaved && !v.locked) {
        if (state.settings.autosave) save(v);
        state.pendingLock ??= { vault: v.id, canCancel, closing };
      } else if (closing) {
        close(v);
      } else {
        v.locked = true;
      }
    }
    recentPasswords = [];
    clearTimeout(clipboardTimer);
    clipboardTimer = undefined;
    if (state.clipboardClearsAt !== null) {
      state.clipboardClearsAt = null;
      emit("clipboardCleared", {});
    }
    changed();
  }

  let clipboardTimer: ReturnType<typeof setTimeout> | undefined;

  // Dropped files, as the real backend keeps them: the latest drop, taken once, by number.
  let latestDrop: { number: number; names: string[] | null } = { number: 0, names: null };
  /** Drops files named `names` at a point of the window, as the OS's drop on Tauri's. */
  function dropFiles(names: string[], x: number, y: number) {
    latestDrop = { number: latestDrop.number + 1, names };
    emit("filesDragged", { at: null });
    emit("filesDropped", { drop: latestDrop.number, at: { x: Math.round(x), y: Math.round(y) }, names });
  }
  function takeDrop(number: number): string[] {
    if (latestDrop.number !== number || !latestDrop.names) {
      throw new MockError("notFound", "Those files were dropped already: drop them again.");
    }
    const names = latestDrop.names;
    latestDrop.names = null;
    return names;
  }
  // In a normal browser, files dragged from the desktop arrive as the page's own drop events:
  // passed on as the backend's, so drop zones can be tried in the mock.
  if (typeof window !== "undefined") {
    window.addEventListener("dragover", (event) => {
      if (!event.dataTransfer?.types.includes("Files")) return;
      event.preventDefault();
      emit("filesDragged", { at: { x: Math.round(event.clientX), y: Math.round(event.clientY) } });
    });
    window.addEventListener("dragleave", (event) => {
      if (event.relatedTarget === null) emit("filesDragged", { at: null });
    });
    window.addEventListener("drop", (event) => {
      const files = [...(event.dataTransfer?.files ?? [])];
      if (files.length === 0) return;
      event.preventDefault();
      dropFiles(files.map((file) => file.name), event.clientX, event.clientY);
    });
  }

  // The passwords the generator gave, until a Vault locks.
  let recentPasswords: { password: string; at: number }[] = [];

  // Files staged for a New Entry, by number.
  const staged = new Map<number, MockAttachment>();
  function stage(names: string[]) {
    return {
      staged: names.map((name) => {
        const id = state.nextId++;
        const attachment: MockAttachment = { name, text: `Attached in the mock backend: ${name}.`, size: 1024 + name.length * 97 };
        staged.set(id, attachment);
        return { id, name, size: attachment.size };
      }),
      errors: [],
    };
  }

  /** The mock's otpauth:// URI for a QR code's picture: a made-up account's. */
  const MOCK_QR_URI = "otpauth://totp/Example:ada@example.com?secret=JBSWY3DPEHPK3PXP&issuer=Example";

  function scheduleCopy(text: string) {
    if (!text) throw new MockError("empty", "That field is empty, so nothing was copied.");
    void navigator.clipboard?.writeText(text).catch(() => {});
    const seconds = state.settings.clipboardClearSeconds;
    clearTimeout(clipboardTimer);
    clipboardTimer = undefined;
    state.clipboardClearsAt = seconds === null ? null : Date.now() / 1000 + seconds;
    if (seconds !== null) {
      clipboardTimer = setTimeout(() => {
        clipboardTimer = undefined;
        state.clipboardClearsAt = null;
        emit("clipboardCleared", {});
        changed();
      }, seconds * 1000);
    }
    changed();
    return { clearsInSeconds: seconds };
  }

  const commands: Commands = {
    getWorkspace: command(() => snapshot()),
    getLaunch: command(() => structuredClone(state.launch)),
    setView: command((view: View) => {
      state.view = view;
      changed();
      return state.revision;
    }),
    noteActivity: command(() => null),
    groupForNewItems: command((scope: Scope) => {
      const v =
        scope.kind === "vault" || scope.kind === "group"
          ? vault(scope.vault)
          : readable().length === 1
            ? readable()[0]!
            : null;
      if (!v) return null;
      const g = scope.kind === "group" ? scope.group : v.groups.find((x) => x.parent === null)!.id;
      return { vault: v.id, group: g };
    }),
    defaultEncryption: command(() => structuredClone(DEFAULT_ENCRYPTION)),
    // The prototype's rates: no key derivation runs in the browser.
    estimateUnlockTime: command(({ kdf }: EncryptionSettings) =>
      kdf.kind === "aesKdf" ? kdf.rounds / 2.4e6 : (kdf.memoryKib / 1024) * kdf.iterations / Math.max(kdf.parallelism, 1) / 420,
    ),
    listPlugins: command(() => plugins.list()),
    choosePluginPackage: command(() => plugins.choose()),
    // A dropped package is offered as a chosen one is: whichever the Plugin scene says.
    inspectPluginPackage: command((path: string) => {
      if (!path.toLowerCase().endsWith(".kfplugin")) throw new MockError("invalid", "Only a keefast Plugin package (.kfplugin) installs a Plugin.");
      const offer = plugins.choose();
      if (!offer) throw new MockError("cancelled", "Cancelled.");
      return offer;
    }),
    installPlugin: command((path: string, digest: string) => plugins.install(path, digest)),
    setPluginEnabled: command((id: string, enabled: boolean) => plugins.setEnabled(id, enabled)),
    removePlugin: command((id: string) => plugins.remove(id)),
    chooseVaultFile: command(() => "~/Vaults/Picked.kdbx"),
    chooseKeyFile: command(() => "~/Vaults/Personal.keyx"),
    chooseNewVaultFile: command(() => "~/Vaults/New Vault.kdbx"),
    createKeyFile: command((near: string | null) => {
      const folder = near?.includes("/") ? near.slice(0, near.lastIndexOf("/")) : "~/Vaults";
      return `${folder}/Vault.keyx`;
    }),
    unlockVault: command(async (location: Location, key) => {
      await new Promise((resolve) => setTimeout(resolve, 600));
      if (key.password === "wrong") throw new MockError("wrongKey", "Wrong master password or Key file.");
      if (!key.password && !key.keyFile) throw new MockError("wrongKey", "Wrong master password or Key file.");
      if (key.keyFile?.includes("missing")) {
        throw new MockError("notFound", "The Key file could not be found.", key.keyFile);
      }
      // The Key file that unlocked it is offered next time; none forgets one remembered.
      if (state.settings.rememberKeyFiles) {
        if (key.keyFile) state.keyFiles.set(location.path, key.keyFile);
        else state.keyFiles.delete(location.path);
      }
      const existing = state.vaults.find((v) => v.location.path === location.path);
      if (existing) {
        existing.locked = false;
        state.view = { scope: { kind: "vault", vault: existing.id }, entry: null };
        changed();
        return existing.id;
      }
      // A fake Vault closed by the "closed" scene opens with its Entries again.
      const reopened = fakeVaults().find((v) => v.location.path === location.path);
      if (reopened && !state.vaults.some((v) => v.id === reopened.id)) {
        state.vaults.push({ ...reopened, locked: false });
        state.vaults.sort((x, y) => x.id - y.id);
        state.recents = state.recents.filter((r) => r.path !== location.path);
        state.view = { scope: { kind: "vault", vault: reopened.id }, entry: null };
        changed();
        return reopened.id;
      }
      if (location.path.includes("Old-2019")) {
        // The prototype's missing Vault file.
        throw new MockError("notFound", "The Vault file could not be found.");
      }
      const id = Math.max(-1, ...state.vaults.map((v) => v.id)) + 1;
      const name = locationView(location).name;
      state.vaults.push({
        id, name, location, locked: false,
        groups: [{ id: "root", name, parent: null }, { id: "bin", name: "Recycle Bin", parent: "root" }],
        entries: [], recycleBin: "bin", recycleBinEnabled: true, browserGroup: null, unsaved: false, saving: false, saveFailed: false,
        sync: location.provider === "dropbox" ? "synced" : null, masterKey: "password", pairings: [], policy: "ask", customIcons: [],
      });
      state.recents = state.recents.filter((r) => r.path !== location.path);
      state.view = { scope: { kind: "vault", vault: id }, entry: null };
      changed();
      return id;
    }),
    createVault: command(async (input) => {
      if (!input.path.trim()) throw new MockError("invalid", "Choose where to save the Vault file.");
      if (!input.key.password && !input.key.keyFile) throw new MockError("invalid", "Set a master password, a Key file, or both.");
      if (state.vaults.some((v) => !v.locked && v.location.path === input.path)) {
        throw new MockError("alreadyOpen", "A Vault from this Vault file is open. Choose another file, or lock and reopen that Vault.");
      }
      // The Vault files the mock knows exist, locked or recent.
      const location: Location = { provider: input.provider, path: input.provider === "dropbox" ? `/${input.path.replace(/^\/+/, "")}` : input.path };
      if ([...state.vaults.map((v) => v.location), ...state.recents].some((l) => l.provider === location.provider && l.path === location.path)) {
        throw new MockError("conflict", "A file is already there. keefast never replaces a file with a new Vault.");
      }
      await new Promise((resolve) => setTimeout(resolve, 600));
      const id = Math.max(-1, ...state.vaults.map((v) => v.id)) + 1;
      const name = input.name.trim() || locationView(location).name;
      state.vaults.push({
        id, name, location, locked: false,
        groups: [{ id: "root", name, parent: null }], entries: [], recycleBin: null, recycleBinEnabled: true, browserGroup: null,
        unsaved: false, saving: false, saveFailed: false, sync: location.provider === "dropbox" ? "synced" : null, masterKey: keyParts(input.key), pairings: [], policy: "ask", customIcons: [],
      });
      state.view = { scope: { kind: "vault", vault: id }, entry: null };
      changed();
      return id;
    }),
    forgetRecent: command((location: Location) => {
      state.recents = state.recents.filter((r) => r.path !== location.path);
      state.keyFiles.delete(location.path);
      changed();
      return null;
    }),
    lockAll: command(() => {
      lockVaults(state.vaults.filter((v) => !v.locked).map((v) => v.id), true);
      return null;
    }),
    lockVault: command((id) => {
      lockVaults([vault(id).id], true);
      return null;
    }),
    closeVault: command((id) => {
      lockVaults([vault(id, false).id], true, true);
      return null;
    }),
    answerLock: command((id, answer) => {
      const v = vault(id);
      if (state.pendingLock?.vault !== id) return null;
      if (answer === "cancel") {
        if (state.pendingLock.canCancel) state.pendingLock = null;
      } else if (answer === "discard") {
        const closing = state.pendingLock.closing;
        state.pendingLock = null;
        v.unsaved = false;
        if (closing) close(v);
        else v.locked = true;
      } else {
        save(v);
      }
      changed();
      return null;
    }),
    saveAll: command(() => {
      for (const v of state.vaults) if (!v.locked && (v.unsaved || v.saveFailed)) save(v);
      changed();
      return null;
    }),
    saveVault: command((id) => {
      save(vault(id));
      changed();
      return null;
    }),
    syncNow: command(() => {
      let started = 0;
      for (const v of state.vaults) {
        if (v.locked || !v.sync || v.saving) continue;
        // Out of reach until Dropbox lets keefast in again.
        if (v.trouble?.reconnect && state.dropboxAccount) {
          v.sync = "error";
          continue;
        }
        v.trouble = null;
        save(v);
        started++;
      }
      changed();
      return started;
    }),
    checkVaultFile: command((id) => {
      const v = vault(id);
      if (v.saving) return false;
      save(v);
      changed();
      return true;
    }),
    listGroups: command((id) => {
      const v = vault(id);
      return groupNode(v, v.groups.find((g) => g.parent === null)!, false);
    }),
    createGroup: command((id, parent, name) => {
      const v = vault(id);
      group(v, parent);
      const made = `g${state.nextId++}`;
      v.groups.push({ id: made, name, parent });
      edited(v);
      return made;
    }),
    renameGroup: command((id, groupId, name) => {
      const v = vault(id);
      group(v, groupId).name = name;
      edited(v);
      return null;
    }),
    moveGroup: command((id, groupId, to) => {
      const v = vault(id);
      const g = group(v, groupId);
      if (g.parent === null) throw new MockError("invalid", "The top Group of a Vault cannot be moved or deleted.");
      if (descendants(v, groupId).has(to)) throw new MockError("invalid", "A Group cannot be moved into itself or its subgroups.");
      group(v, to);
      g.parent = to;
      edited(v);
      return null;
    }),
    deleteGroup: command((id, groupId) => {
      const v = vault(id);
      const g = group(v, groupId);
      if (g.parent === null) throw new MockError("invalid", "The top Group of a Vault cannot be moved or deleted.");
      if (v.recycleBin && v.recycleBinEnabled && !inBin(v, groupId)) {
        g.parent = v.recycleBin;
      } else {
        const gone = descendants(v, groupId);
        v.groups = v.groups.filter((x) => !gone.has(x.id));
        v.entries = v.entries.filter((e) => !gone.has(e.group));
      }
      edited(v);
      return null;
    }),
    deletesGroupForGood: command((id, groupId) => {
      const v = vault(id);
      return !v.recycleBin || !v.recycleBinEnabled || inBin(v, groupId);
    }),
    emptyRecycleBin: command((id) => {
      const v = vault(id);
      if (!v.recycleBin) return { entries: 0, groups: 0 };
      const inside = descendants(v, v.recycleBin);
      inside.delete(v.recycleBin);
      const entries = v.entries.filter((e) => e.group === v.recycleBin || inside.has(e.group)).length;
      if (entries === 0 && inside.size === 0) return { entries: 0, groups: 0 };
      v.entries = v.entries.filter((e) => e.group !== v.recycleBin && !inside.has(e.group));
      v.groups = v.groups.filter((g) => !inside.has(g.id));
      if (state.view.entry && state.view.entry.vault === id && !v.entries.some((e) => e.id === state.view.entry!.entry)) {
        state.view = { ...state.view, entry: null };
      }
      edited(v);
      return { entries, groups: inside.size };
    }),
    setBrowserGroup: command((id, groupId) => {
      const v = vault(id);
      if (inBin(v, groupId)) throw new MockError("invalid", "Entries from the browser can't be saved in the Recycle Bin.");
      v.browserGroup = groupId;
      edited(v);
      return null;
    }),
    listEntries: command(async (query: EntryQuery) => {
      const terms = parseQuery(query.search);
      // Recently modified is newest first, whatever the sort.
      const recent = query.scope.kind === "smartList" && query.scope.list === "recentlyModified";
      const sort = recent ? "modified" : query.sort;
      const reversed = !recent && query.reversed;
      const listed = scoped(query.scope)
        .map(([v, e]) => ({ v, e, found: searchEntry(searchable(v, e), terms) }))
        .filter((x): x is { v: MockVault; e: MockEntry; found: NonNullable<ReturnType<typeof searchEntry>> } => x.found !== null)
        .sort((a, b) => {
          if (b.found.score !== a.found.score) return b.found.score - a.found.score;
          const [ka, kb] = [sortKey(a.e, sort), sortKey(b.e, sort)];
          // Entries without the value stay last either way round.
          const [ea, eb] = [ka === "\uffff", kb === "\uffff"];
          if (ea !== eb) return ea ? 1 : -1;
          const order = ka < kb ? -1 : ka > kb ? 1 : 0;
          return reversed ? -order : order;
        })
        .map(({ v, e, found }) => labelled({ ...summary(v, e), hits: terms.length ? found.hits : null }, e));
      return Promise.all(listed);
    }),
    // A stand-in for the backend's fuzzy matching: each word must be in the name as typed.
    searchPalette: command(async (search: string, names: string[]): Promise<PaletteMatches> => {
      const terms = parseQuery(search);
      // Commands match only words: a query with operators is for Entries.
      const words = terms.every((term) => term.kind === "word" && !term.negated && term.only === null) ? terms.map((term) => (term.kind === "word" ? term.word : "")) : null;
      const all = scoped({ kind: "allVaults" })
        .filter(([v, e]) => !inBin(v, e.group))
        .map(([v, e]) => ({ v, e, found: searchEntry(searchable(v, e), terms), title: words ? nameMatch(e.title, words) : null }))
        .filter((x) => x.found !== null)
        .sort((a, b) => (b.title?.score ?? b.found!.score) - (a.title?.score ?? a.found!.score) || a.e.title.localeCompare(b.e.title));
      const found = all.slice(0, 5);
      return {
        names: names.map((name) => (words ? nameMatch(name, words) : null)),
        entries: await Promise.all(found.map(async ({ v, e, found, title }) => ({ entry: await labelled(summary(v, e), e), found: title ?? { score: found!.score, positions: [] } }))),
        more: all.length - found.length,
      };
    }),
    getEntry: command(async (id, entryId): Promise<EntryDetail> => {
      const [v, e] = entryOf(id, entryId);
      return {
        ...(await labelled(summary(v, e), e)),
        rawTitle: e.title,
        notes: e.notes,
        additionalUrls: e.additionalUrls ?? [],
        customFields: fieldViews(e.fields),
        facets: await facetsOf(e.fields, plugins.runs),
        attachments: e.attachments.map((a, index) => ({
          index,
          name: a.name,
          size: a.size,
          preview: a.text !== undefined ? "text" : a.image !== undefined ? "image" : "none",
        })),
        totp: e.totp && { status: "ready", digits: e.totp.digits, period: e.totp.period, algorithm: e.totp.algorithm, steam: false },
        strength: e.password ? estimateStrength(e.password) : null,
        historyCount: e.history.length,
        rememberedAccess: e.access,
        hiddenFromBrowser: e.hiddenFromBrowser ?? false,
        groupPath: groupPath(v, e.group),
        deletesForGood: !v.recycleBin || !v.recycleBinEnabled || inBin(v, e.group),
      };
    }),
    listFacets: command(() => facetTemplates(plugins.runs)),
    formatOwnedField: command(async (plugin, facet, key, value) => {
      const formatted = await formatOwned(plugin, facet, key, value, plugins.runs);
      if (formatted === null) throw new MockError("notFound", "That Plugin isn't installed.");
      return formatted;
    }),
    validateOwnedField: command(async (plugin, facet, key, value) => {
      const problem = await validateOwned(plugin, facet, key, value, plugins.runs);
      if (problem === undefined) throw new MockError("notFound", "That Plugin isn't installed.");
      return problem;
    }),
    revealPassword: command((id, entryId) => entryOf(id, entryId)[1].password),
    revealCustomField: command((id, entryId, name) => {
      const field = entryOf(id, entryId)[1].fields.find((f) => f.name === name);
      if (!field) throw notFound();
      return field.value;
    }),
    createEntry: command((id, groupId, input) => {
      const v = vault(id);
      group(v, groupId);
      const made: MockEntry = {
        id: `n${state.nextId++}`, title: "", brand: "", username: "", password: "", url: "", notes: "", tags: [],
        color: null, icon: { kind: "standard", number: 0 }, totp: null, attachments: [], fields: [], expires: null,
        created: now(), modified: now(), group: groupId, previousGroup: null, history: [], access: [],
        ...fieldsFrom(input, null),
      };
      v.entries.push(made);
      edited(v);
      return made.id;
    }),
    updateEntry: command((id, entryId, input, seenModified) => {
      const [v, e] = entryOf(id, entryId);
      if (seenModified !== null && e.modified !== seenModified) {
        throw new MockError("entryChanged", "This Entry changed while you were editing it: changes made elsewhere were Merged into it.");
      }
      const next = fieldsFrom(input, e);
      keepHistory(e);
      Object.assign(e, next);
      edited(v);
      return null;
    }),
    addTags: command((id, entryId, text) => {
      const [v, e] = entryOf(id, entryId);
      const added = [...new Set(text.split(/[,;:]/).map((tag) => tag.trim()))].filter((tag) => tag && !e.tags.includes(tag));
      if (added.length === 0) return null;
      keepHistory(e);
      e.tags = [...e.tags, ...added];
      edited(v);
      return null;
    }),
    removeTag: command((id, entryId, tag) => {
      const [v, e] = entryOf(id, entryId);
      if (!e.tags.includes(tag)) return null;
      keepHistory(e);
      e.tags = e.tags.filter((other) => other !== tag);
      edited(v);
      return null;
    }),
    moveEntry: command((id, entryId, to) => {
      const [v, e] = entryOf(id, entryId);
      group(v, to);
      moveTo(e, to);
      edited(v);
      return null;
    }),
    deleteEntry: command((id, entryId) => {
      const [v, e] = entryOf(id, entryId);
      removeEntry(v, e);
      edited(v);
      return null;
    }),
    restoreEntry: command((id, entryId) => {
      const [v, e] = entryOf(id, entryId);
      const to = restoreEntryIn(v, e);
      edited(v);
      return to;
    }),
    duplicateEntry: command((id, entryId) => {
      const [v, e] = entryOf(id, entryId);
      if (inBin(v, e.group)) throw new MockError("invalid", "Restore the Entry from the Recycle Bin first.");
      const copy: MockEntry = {
        ...structuredClone(e),
        id: `e${state.nextId++}`,
        title: `${e.title} - Copy`,
        created: now(),
        modified: now(),
        previousGroup: null,
        history: [],
        // Access decisions stay with the original: a site asks again for the copy.
        access: [],
      };
      v.entries.splice(v.entries.indexOf(e) + 1, 0, copy);
      edited(v);
      return copy.id;
    }),
    moveEntries: command((id, keys, to) => {
      const v = vault(id);
      group(v, to);
      return eachEntry(keys, (ev, e) => {
        if (ev !== v || e.group === to) return false;
        moveTo(e, to);
        return true;
      });
    }),
    deleteEntries: command((keys) =>
      eachEntry(keys, (v, e) => {
        removeEntry(v, e);
        return true;
      }),
    ),
    entriesDeletedForGood: command((keys) =>
      keys.filter(({ vault: id, entry }) => {
        const v = state.vaults.find((x) => x.id === id && !x.locked);
        const e = v?.entries.find((x) => x.id === entry);
        return !!v && !!e && (!v.recycleBin || !v.recycleBinEnabled || inBin(v, e.group));
      }).length,
    ),
    restoreEntries: command((keys) =>
      eachEntry(keys, (v, e) => {
        restoreEntryIn(v, e);
        return true;
      }),
    ),
    editEntries: command((keys, edit) =>
      eachEntry(keys, (_, e) => {
        if (edit.kind === "addTags") {
          const added = [...new Set(edit.text.split(/[,;:]/).map((tag) => tag.trim()))].filter((tag) => tag && !e.tags.includes(tag));
          if (added.length === 0) return true;
          keepHistory(e);
          e.tags = [...e.tags, ...added];
        } else {
          if (e.color === edit.color) return true;
          keepHistory(e);
          e.color = edit.color;
        }
        return true;
      }),
    ),
    setTagColor: command((id, tag, color) => {
      const v = vault(id);
      const colors = { ...v.tagColors };
      if (colors[tag] === (color ?? undefined)) return null;
      if (color) colors[tag] = color;
      else delete colors[tag];
      v.tagColors = colors;
      edited(v);
      return null;
    }),
    openEntryUrl: command((id, entryId, link: EntryLink) => {
      const e = entryOf(id, entryId)[1];
      const url = (link.kind === "url" ? e.url : link.kind === "additionalUrl" ? (e.additionalUrls?.[link.index] ?? "") : link.url).trim();
      const bare = link.kind !== "inNotes" && /^[^\s:/]+(:\d+)?(\/\S*)?$/.test(url) && url !== "";
      const web = (/^https?:\/\/\S+$/i.test(url) && (link.kind !== "inNotes" || e.notes.includes(url))) || bare;
      if (!web) throw new MockError("invalid", "keefast opens only web addresses, starting with http or https.");
      // The mock doesn't open tabs: screenshots and tests would collect them.
      console.info(`keefast mock: would open ${url} in the browser`);
      return null;
    }),
    setHiddenFromBrowser: command((id, entryId, hidden: boolean) => {
      const [v, e] = entryOf(id, entryId);
      e.hiddenFromBrowser = hidden;
      edited(v);
      return null;
    }),
    forgetAccess: command((id, entryId, host) => {
      const [v, e] = entryOf(id, entryId);
      e.access = host === null ? [] : e.access.filter((a) => a.host !== host);
      edited(v);
      return null;
    }),
    getEntryHistory: command((id, entryId): EntryVersion[] => {
      const [, e] = entryOf(id, entryId);
      // The protected fields both have whose values differ, as the backend tells them.
      const protectedChanges = (a: MockField[], b: MockField[]) =>
        a
          .filter((field) => {
            const other = b.find((o) => o.name === field.name);
            return other !== undefined && (field.protected || other.protected) && field.value !== other.value;
          })
          .map((field) => field.name);
      const [v] = entryOf(id, entryId);
      return e.history.map((version, index) => {
        const previous = e.history[index - 1];
        return {
          index,
          modified: version.modified,
          title: version.title || "(untitled)",
          username: version.username,
          url: version.url,
          notes: version.notes,
          hasPassword: version.password !== "",
          passwordIsCurrent: version.password === e.password,
          passwordIsPrevious: previous !== undefined && version.password === previous.password,
          customFields: fieldViews(version.fields),
          tags: version.tags,
          color: version.color,
          icon: icon(v, { ...e, icon: version.icon ?? e.icon }),
          expires: version.expires === undefined ? e.expires : version.expires,
          totp: version.totp ? "set" : "none",
          attachments: version.attachments,
          protectedChangedFromPrevious: previous ? protectedChanges(version.fields, previous.fields) : [],
          protectedChangedFromCurrent: protectedChanges(version.fields, e.fields),
        };
      });
    }),
    revealVersionPassword: command((id, entryId, index) => {
      const version = entryOf(id, entryId)[1].history[index];
      if (!version) throw new MockError("notFound", "That version is no longer in the Entry's history.");
      return version.password;
    }),
    revealVersionCustomField: command((id, entryId, index, field) => {
      const value = entryOf(id, entryId)[1].history[index]?.fields[field]?.value;
      if (value === undefined) throw notFound();
      return value;
    }),
    copyVersionField: command((id, entryId, index, field: VersionField) => {
      const version = entryOf(id, entryId)[1].history[index];
      if (!version) throw new MockError("invalid", "That version is no longer in the Entry's history.");
      const text =
        field.kind === "customField" ? version.fields[field.index]?.value
        : field.kind === "password" ? version.password
        : version[field.kind];
      if (text === undefined) throw notFound();
      return scheduleCopy(text);
    }),
    // The mock keeps an old version's attachments by name: one the Entry still has shows as it is now.
    previewVersionAttachment: command((id, entryId, index, attachment) => {
      const [, e] = entryOf(id, entryId);
      const name = e.history[index]?.attachments[attachment];
      if (name === undefined) throw notFound();
      const now = e.attachments.find((a) => a.name === name);
      if (now?.image !== undefined) return { kind: "image" as const, dataUrl: now.image };
      return { kind: "text" as const, text: now?.text ?? `${name}, as it was in this version.`, cut: false };
    }),
    saveVersionAttachment: command((id, entryId, index, attachment) => {
      const name = entryOf(id, entryId)[1].history[index]?.attachments[attachment];
      if (name === undefined) throw notFound();
      return `~/Downloads/${name}`;
    }),
    deleteEntryVersions: command((id, entryId, versions: VersionRef[]) => {
      const [v, e] = entryOf(id, entryId);
      // Only the versions the user was shown: the history may have moved since.
      if (versions.some((version) => e.history[version.index]?.modified !== version.modified)) {
        throw new MockError("conflict", "The Entry's history changed since you chose. Look at it again.");
      }
      const indexes = versions.map((version) => version.index);
      e.history = e.history.filter((_, index) => !indexes.includes(index));
      edited(v);
      return null;
    }),
    restoreEntryVersion: command((id, entryId, index) => {
      const [v, e] = entryOf(id, entryId);
      const version = e.history[index];
      if (!version) throw new MockError("invalid", "That version is no longer in the Entry's history.");
      keepHistory(e);
      Object.assign(e, { ...structuredClone(version), modified: now(), attachments: e.attachments });
      edited(v);
      return null;
    }),
    getTotpCode: command((id, entryId) => {
      const totp = entryOf(id, entryId)[1].totp;
      return totp && totpCode(totp);
    }),
    revealTotpSetup: command((id, entryId) => {
      const totp = entryOf(id, entryId)[1].totp;
      return totp && { secretOrUri: totp.secret, algorithm: totp.algorithm, digits: String(totp.digits), period: String(totp.period) };
    }),
    previewTotp: command((setup: TotpSetup) => totpCode(parseTotp(setup))),
    setTotp: command((id, entryId, setup) => {
      const [v, e] = entryOf(id, entryId);
      const totp = parseTotp(setup);
      keepHistory(e);
      e.totp = totp;
      edited(v);
      return null;
    }),
    removeTotp: command((id, entryId) => {
      const [v, e] = entryOf(id, entryId);
      keepHistory(e);
      e.totp = null;
      edited(v);
      return null;
    }),
    showTotpQr: command((id, entryId) => {
      const totp = entryOf(id, entryId)[1].totp;
      if (!totp) throw new MockError("notFound", "This Entry has no TOTP.");
      return mockQr(totp.secret);
    }),
    copyTotpSecret: command((id, entryId, part) => {
      const [, e] = entryOf(id, entryId);
      if (!e.totp) throw new MockError("notFound", "This Entry has no TOTP.");
      return scheduleCopy(part === "secret" ? e.totp.secret : `otpauth://totp/${encodeURIComponent(e.title)}?secret=${e.totp.secret}`);
    }),
    readTotpQrPicture: command((picture: string) => {
      if (!picture) throw new MockError("invalid", "That isn't a picture keefast can read: use a PNG, JPEG, GIF, BMP or WebP.");
      return MOCK_QR_URI;
    }),
    readDroppedTotpQr: command((drop: number) => {
      const [name] = takeDrop(drop);
      if (!name || !/\.(png|jpe?g|gif|bmp|webp)$/i.test(name)) {
        throw new MockError("invalid", "That isn't a picture keefast can read: use a PNG, JPEG, GIF, BMP or WebP.");
      }
      if (/blank|noqr/i.test(name)) throw new MockError("invalid", "No QR code was found in that picture. Try a sharper or larger one.");
      return MOCK_QR_URI;
    }),
    pickTotpQrPicture: command(() => MOCK_QR_URI),
    stageAttachments: command(() => stage(["recovery-codes.txt"])),
    stageDroppedFiles: command((drop: number) => stage(takeDrop(drop))),
    // Files dropped on the window as a whole, sorted as the backend sorts them: a Vault file is
    // offered as a launch's is, with the Key file dropped with it; else a Key file or a Plugin
    // package goes to the window.
    openDroppedFiles: command((drop: number) => {
      const path = (name: string | undefined) => (name === undefined ? null : `/home/me/Downloads/${name}`);
      const names = takeDrop(drop);
      const ends = (end: string) => (name: string) => name.toLowerCase().endsWith(end);
      const vaultFile = path(names.find(ends(".kdbx")));
      const pluginPackage = path(names.find(ends(".kfplugin")));
      const keyFile = path(names.find((name) => !ends(".kdbx")(name) && !ends(".kfplugin")(name)));
      if (vaultFile) {
        state.launch = { vaultFile: { provider: "local", path: vaultFile }, keyFile, number: state.launch.number + 1 };
        emit("launched", {});
      } else if (keyFile || pluginPackage) {
        emit("filesOffered", { keyFile, pluginPackage });
      }
      return null;
    }),
    attachStaged: command((id, entryId, ids: number[]) => {
      const [v, e] = entryOf(id, entryId);
      const taken = ids.flatMap((n) => {
        const attachment = staged.get(n);
        staged.delete(n);
        return attachment ? [attachment] : [];
      });
      if (taken.length === 0) return { added: [], errors: [] };
      keepHistory(e);
      const added = taken.map((attachment) => {
        let name = attachment.name;
        for (let n = 2; e.attachments.some((a) => a.name === name); n++) name = attachment.name.replace(/(\.[^.]*)?$/, ` (${n})$1`);
        e.attachments.push({ ...attachment, name });
        return name;
      });
      edited(v);
      return { added, errors: [] };
    }),
    discardStaged: command((ids: number[]) => {
      for (const n of ids) staged.delete(n);
      return null;
    }),
    addAttachments: command((id, entryId) => {
      const [v, e] = entryOf(id, entryId);
      let name = "notes.txt";
      for (let n = 2; e.attachments.some((a) => a.name === name); n++) name = `notes (${n}).txt`;
      keepHistory(e);
      e.attachments.push({ name, text: "Attached in the mock backend.", size: 29 });
      edited(v);
      return { added: [name], errors: [] };
    }),
    removeAttachment: command((id, entryId, index) => {
      const [v, e] = entryOf(id, entryId);
      if (!e.attachments[index]) throw notFound();
      keepHistory(e);
      e.attachments.splice(index, 1);
      edited(v);
      return null;
    }),
    previewAttachment: command((id, entryId, index) => {
      const attachment = entryOf(id, entryId)[1].attachments[index];
      if (!attachment) throw notFound();
      if (attachment.text !== undefined) return { kind: "text" as const, text: attachment.text, cut: false };
      if (attachment.image !== undefined) return { kind: "image" as const, dataUrl: attachment.image };
      return { kind: "none" as const };
    }),
    saveAttachment: command((id, entryId, index) => {
      const attachment = entryOf(id, entryId)[1].attachments[index];
      if (!attachment) throw notFound();
      return `~/Downloads/${attachment.name}`;
    }),
    listCustomIcons: command((id) => vault(id).customIcons.map((c) => ({ id: c.id, url: c.png }))),
    importCustomIcon: command((id) => {
      const v = vault(id);
      const made = `i${state.nextId++}`;
      const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><circle cx="16" cy="16" r="14" fill="#a970ff"/></svg>`;
      v.customIcons.push({ id: made, png: `data:image/svg+xml,${encodeURIComponent(svg)}` });
      edited(v);
      return made;
    }),
    copyField: command((id, entryId, field: CopyTarget) => {
      const [, e] = entryOf(id, entryId);
      const text =
        field.kind === "username" ? e.username
        : field.kind === "password" ? e.password
        : field.kind === "url" ? e.url
        : field.kind === "totp" ? (e.totp ? totpCode(e.totp).code : "")
        : field.kind === "nextTotp" ? (e.totp ? totpCode(e.totp).next : "")
        : field.kind === "notes" ? e.notes
        : field.kind === "additionalUrl" ? (e.additionalUrls?.[field.index] ?? "")
        : (e.fields.find((f) => f.name === field.name)?.value ?? "");
      return scheduleCopy(text);
    }),
    copyText: command((text: string, _sensitive: boolean) => scheduleCopy(text)),
    clearClipboardNow: command(() => {
      clearTimeout(clipboardTimer);
      clipboardTimer = undefined;
      if (state.clipboardClearsAt !== null) {
        state.clipboardClearsAt = null;
        emit("clipboardCleared", {});
      }
      changed();
      return null;
    }),
    generatorLimits: command(() => ({ maxLength: 256, maxWords: 40, symbols: "!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~", lookalikes: "0O1Il|8B6G" })),
    setGeneratorSettings: command((settings: GeneratorOptions) => {
      state.settings.generator = structuredClone(settings);
      changed();
      return null;
    }),
    generatePassword: command((settings) => generate(settings ?? state.settings.generator)),
    rememberGenerated: command((password: string) => {
      if (password) recentPasswords = [{ password, at: Date.now() }, ...recentPasswords.filter((p) => p.password !== password)].slice(0, 10);
      return null;
    }),
    recentPasswords: command(() =>
      recentPasswords.map((p) => ({ password: p.password, secondsAgo: Math.floor((Date.now() - p.at) / 1000) })),
    ),
    forgetRecentPasswords: command(() => {
      recentPasswords = [];
      return null;
    }),
    estimateStrength: command((password) => estimateStrength(password)),
    getSettings: command((): AppSettings => {
      const { browserIntegration, ...settings } = state.settings;
      return {
        ...structuredClone(settings),
        browser: browserIntegration ? BROWSER_STATUS[state.browserHosts] : { enabled: false, message: null, error: false, browsers: [] },
        trayAvailable: state.trayAvailable,
        configError: state.configError,
      };
    }),
    setTheme: command((theme) => {
      state.settings.theme = theme;
      changed();
      return null;
    }),
    setIdleLockAfter: command((seconds) => {
      state.settings.idleLockSeconds = seconds || null;
      changed();
      return null;
    }),
    setLockOnOsLock: command((enabled) => {
      state.settings.lockOnOsLock = enabled;
      changed();
      return null;
    }),
    setClipboardClearAfter: command((seconds) => {
      state.settings.clipboardClearSeconds = seconds || null;
      changed();
      return null;
    }),
    setAutosave: command((enabled) => {
      state.settings.autosave = enabled;
      changed();
      return null;
    }),
    setBrowserIntegration: command((enabled) => {
      state.settings.browserIntegration = enabled;
      // Turned on again, the native host registers anew: as the real one, it works this time.
      if (enabled) state.browserHosts = "ok";
      changed();
      return null;
    }),
    setRememberKeyFiles: command((enabled) => {
      state.settings.rememberKeyFiles = enabled;
      if (!enabled) state.keyFiles.clear();
      changed();
      return null;
    }),
    setCloseToTray: command((enabled) => {
      state.settings.closeToTray = enabled;
      changed();
      return null;
    }),
    // A browser tab can't quit: the mock asks about unsaved changes, as the app does, and
    // otherwise only answers.
    quit: command(() => {
      const unsaved = state.vaults.filter((v) => !v.locked && v.unsaved);
      if (unsaved.length === 0) return null;
      state.quitAsked = true;
      if (state.settings.autosave) unsaved.forEach(save);
      changed();
      return null;
    }),
    answerQuit: command((answer) => {
      if (!state.quitAsked) return null;
      if (answer === "save") {
        for (const v of state.vaults) if (!v.locked && v.unsaved) save(v);
      } else {
        state.quitAsked = false;
      }
      changed();
      return null;
    }),
    setCheckForUpdates: command((enabled: boolean) => {
      state.settings.checkForUpdates = enabled;
      changed();
      return null;
    }),
    getUpdates: command(() => structuredClone(state.updates)),
    checkForUpdatesNow: command(async () => {
      setUpdates({ kind: "checking" });
      await new Promise((resolve) => setTimeout(resolve, 600));
      setUpdates(state.release ? { kind: "available", update: mockRelease(state.release) } : { kind: "upToDate", checkedAt: Math.floor(Date.now() / 1000) });
      return structuredClone(state.updates);
    }),
    // Downloads in a few steps, then "restarts" into the new version.
    installUpdate: command(() => {
      const status = state.updates.status;
      if (status.kind !== "available" && status.kind !== "failed") throw new MockError("notFound", "There's no update to install.");
      if (!state.updates.installsUpdates) throw new MockError("unavailable", "This copy of keefast doesn't update itself: download the new version from its release page.");
      const update = mockRelease(state.release ?? "0.2.0");
      [0, 0.25, 0.5, 0.75, 1].forEach((progress, step) => setTimeout(() => setUpdates({ kind: "downloading", update, progress }), step * 500));
      setTimeout(() => {
        state.updates = { ...state.updates, currentVersion: update.version };
        state.release = null;
        setUpdates({ kind: "upToDate", checkedAt: Math.floor(Date.now() / 1000) });
      }, 3000);
      return null;
    }),
    openReleasePage: command(() => null),
    getStartOnBoot: command(() => state.startOnBoot),
    setStartOnBoot: command((enabled) => {
      state.startOnBoot = enabled;
      return null;
    }),
    setDownloadFavicons: command((enabled) => {
      state.settings.downloadFavicons = enabled;
      changed();
      return null;
    }),
    // The checks of the backend's `shortcuts::check`, briefly.
    setShortcut: command((name: string, keys: string | null) => {
      const changedKeys = { ...state.settings.shortcuts };
      if (keys === null) delete changedKeys[name];
      else {
        if (!(name in DEFAULT_SHORTCUTS) || FIXED_SHORTCUTS.includes(name as ShortcutName)) throw new MockError("invalid", "This shortcut can't be changed.");
        const others = Object.entries(SHORTCUTS).filter(([other]) => other !== name).map(([, taken]) => ({ keys: taken }));
        if (holderOf(keys, others)) throw new MockError("invalid", `${keys} is taken by another of keefast's shortcuts.`);
        const held = [...shortcutsOf(plugins.runs).given.values()].map((taken) => ({ keys: [taken] }));
        if (holderOf(keys, held)) throw new MockError("invalid", `${keys} is taken by the Card Plugin.`);
        changedKeys[name] = [keys];
      }
      state.settings.shortcuts = changedKeys;
      changed();
      return null;
    }),
    setGroupCollapsed: command((groupId, collapsed) => {
      const groups = new Set(state.settings.collapsedGroups);
      if (collapsed) groups.add(groupId);
      else groups.delete(groupId);
      state.settings.collapsedGroups = [...groups];
      return null;
    }),
    setEntryListOrder: command((order) => {
      state.settings.entryList = order;
      return null;
    }),
    setPaneWidths: command((widths) => {
      state.settings.paneWidths = widths;
      return null;
    }),
    getVaultSettings: command((id) => {
      const v = vault(id);
      return {
        vault: v.id,
        name: v.name,
        location: locationView(v.location),
        saveStatus: v.saving ? "saving" : v.saveFailed ? "failed" : v.unsaved ? "unsaved" : "saved",
        syncStatus: v.sync,
        masterKey: v.masterKey,
        encryption: structuredClone(state.encryption.get(v.id) ?? DEFAULT_ENCRYPTION),
        recycleBinEnabled: v.recycleBinEnabled,
        defaultAccessPolicy: v.policy,
        pairings: v.pairings.map((pairing) => ({ ...pairing, shownName: pairing.label ?? pairing.name })),
        browserGroup: v.browserGroup,
        browserGroupName: v.browserGroup ? group(v, v.browserGroup).name : null,
      };
    }),
    changeVaultKey: command((id, input) => {
      const v = vault(id);
      if (input.newKey && !input.newKey.password && !input.newKey.keyFile) {
        throw new MockError("invalid", "Set a master password, a Key file, or both.");
      }
      const kdf = input.encryption.kdf;
      if (kdf.kind !== "aesKdf" && kdf.iterations < 1) throw new MockError("invalid", "Argon2 needs 1 to 4294967295 iterations.");
      if (kdf.kind === "aesKdf" && kdf.rounds < 1) throw new MockError("invalid", "AES-KDF needs at least 1 round.");
      state.encryption.set(v.id, structuredClone(input.encryption));
      if (input.newKey) v.masterKey = keyParts(input.newKey);
      v.unsaved = true;
      save(v);
      changed();
      return null;
    }),
    renameVault: command((id, name) => {
      const v = vault(id);
      v.name = name.trim() || locationView(v.location).name;
      edited(v);
      return null;
    }),
    setRecycleBinEnabled: command((id, enabled) => {
      const v = vault(id);
      if (v.recycleBinEnabled === enabled) return null;
      v.recycleBinEnabled = enabled;
      edited(v);
      return null;
    }),
    showVaultFileInFolder: command((id) => {
      const v = vault(id);
      if (v.location.provider !== "local") throw new MockError("invalid", "Only a Vault file on this computer can be shown in a folder.");
      return null;
    }),
    setDefaultAccessPolicy: command((id, policy) => {
      const v = vault(id);
      v.policy = policy;
      edited(v);
      return null;
    }),
    renamePairing: command((id, name, to: string) => {
      const v = vault(id);
      const pairing = v.pairings.find((p) => p.name === name);
      if (!pairing) throw new MockError("invalid", "This browser is no longer paired with the Vault.");
      const label = to.trim();
      if (!label) throw new MockError("invalid", "Give this browser a name.");
      if (v.pairings.some((p) => p !== pairing && (p.name === label || p.label === label))) throw new MockError("invalid", "This Vault already has a browser with this name.");
      pairing.label = label === name ? undefined : label;
      edited(v);
      return null;
    }),
    revokePairing: command((id, name) => {
      const v = vault(id);
      if (!v.pairings.some((p) => p.name === name)) throw new MockError("invalid", "This browser is no longer paired with the Vault.");
      v.pairings = v.pairings.filter((p) => p.name !== name);
      edited(v);
      return null;
    }),
    getAgentSettings: command((id) => {
      const v = vault(id);
      const agentGroup = v.agentGroup ? v.groups.find((g) => g.id === v.agentGroup) : undefined;
      return {
        agentGroup: agentGroup?.id ?? null,
        agentGroupName: agentGroup?.name ?? null,
        defaultAgentPolicy: v.agentPolicy ?? "ask",
        groups: scopeGroups(v),
        pairings: (v.agentPairings ?? []).filter((p) => !p.gateway).map(pairingView),
        gateways: (v.agentPairings ?? []).filter((p) => p.gateway).map(pairingView),
        hiddenGroups: markedHidden(v),
      };
    }),
    setAgentGroup: command((id, groupId) => {
      const v = vault(id);
      group(v, groupId);
      v.agentGroup = groupId;
      edited(v);
      return null;
    }),
    setDefaultAgentPolicy: command((id, policy) => {
      const v = vault(id);
      v.agentPolicy = policy;
      edited(v);
      return null;
    }),
    createAgentPairing: command((id, name, scope, canCreate) => createPairing(id, name, scope, canCreate, false)),
    createGatewayPairing: command((id, name, scope, canWrite) => createPairing(id, name, scope, canWrite, true)),
    setAgentPairingAccess: command((id, pairingId, scope, canCreate) => {
      const v = vault(id);
      const pairing = v.agentPairings?.find((p) => p.id === pairingId);
      if (!pairing) throw new MockError("invalid", "This Agent pairing was revoked.");
      // A narrower scope removes the Standing approvals on Groups it no longer reaches.
      const before = reachedGroups(v, pairing);
      pairing.scope = [...new Set(scope)];
      pairing.canCreate = canCreate;
      const after = reachedGroups(v, pairing);
      pairing.standingApprovals = pairing.standingApprovals?.filter((approval) => !before.has(approval.group) || after.has(approval.group));
      edited(v);
      return null;
    }),
    setPairingWritesInScope: command((id, pairingId, on) => {
      const v = vault(id);
      const pairing = v.agentPairings?.find((p) => p.id === pairingId);
      if (!pairing) throw new MockError("invalid", "This Agent pairing was revoked.");
      pairing.mayWriteInScope = on;
      edited(v);
      return null;
    }),
    getStandingApprovals: command((id, pairingId) => {
      const v = vault(id);
      const pairing = agentPairing(v, pairingId);
      const groups = scopeGroups(v);
      const reached = reachedGroups(v, pairing);
      const now = Date.now() / 1000;
      return [...(pairing.standingApprovals ?? [])]
        .sort((a, b) => groups.findIndex((g) => g.id === a.group) - groups.findIndex((g) => g.id === b.group))
        .map((approval) => ({
          group: approval.group,
          path: groups.find((g) => g.id === approval.group)?.path ?? null,
          inScope: reached.has(approval.group),
          readable: !approval.unreadable,
          endsAt: approval.unreadable ? null : approval.endsAt,
          ended: !approval.unreadable && approval.endsAt !== null && approval.endsAt <= now,
          shells: !approval.unreadable && approval.shells,
        }));
    }),
    setStandingApproval: command((id, pairingId, groupId, endsAt, shells) => {
      const v = vault(id);
      const pairing = agentPairing(v, pairingId);
      if (!reachedGroups(v, pairing).has(groupId))
        throw new MockError("invalid", "A Standing approval goes on a Group this Agent reaches: give it the Group first.");
      const others = (pairing.standingApprovals ?? []).filter((approval) => approval.group !== groupId);
      pairing.standingApprovals = [...others, { group: groupId, endsAt, shells }];
      edited(v);
      return null;
    }),
    removeStandingApproval: command((id, pairingId, groupId) => {
      const v = vault(id);
      const pairing = agentPairing(v, pairingId);
      pairing.standingApprovals = (pairing.standingApprovals ?? []).filter((approval) => approval.group !== groupId);
      edited(v);
      return null;
    }),
    revokeAgentPairing: command((id, pairingId) => {
      const v = vault(id);
      if (!v.agentPairings?.some((p) => p.id === pairingId)) throw new MockError("invalid", "This Agent pairing was revoked.");
      v.agentPairings = v.agentPairings.filter((p) => p.id !== pairingId);
      edited(v);
      return null;
    }),
    getAiTools: command((id) => {
      const v = vault(id);
      return AI_TOOLS.map((tool) => {
        const held = heldBy(tool.tool);
        const connection: AiToolConnection = !state.aiTools.has(tool.tool)
          ? { kind: "none" }
          : held && held.vault === v.id && !held.gateway
            ? { kind: "here", pairing: held.pairing, pairingName: held.pairingName }
            : { kind: "elsewhere", heldBy: held, hasToken: true };
        return { ...tool, connection };
      });
    }),
    connectAiTool: command((id, tool, name, scope, unattended) => {
      const v = vault(id);
      const known = AI_TOOLS.find((candidate) => candidate.tool === tool);
      const notes: string[] = [];
      const approve = (pairing: MockAgentPairing) => {
        pairing.standingApprovals = unattended
          ? unattendedGroups(v, [pairing.group, ...scope]).map((group) => ({ group, endsAt: null, shells: false }))
          : [];
      };
      const shellNote = known?.shellNotGiven
        ? `Its shell doesn't get KEEFAST_AGENT_TOKEN: ${known.shellNotGiven} For keefast-agent run and store, set it yourself to the token in its config.`
        : null;
      const written = (pairing: MockAgentPairing, configPath: string) => ({
        pairing: pairingView(pairing),
        configPath,
        linkTarget: null,
        backups: [`/home/you/.local/share/keefast/connect-backups/${tool.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`)}/${configPath.split("/").at(-1)}.20261216T120000Z`],
        snippet: null,
        shellFile: known?.shellNotGiven ? null : (SHELL_FILES[tool] ?? null),
        notes: [...notes, ...(shellNote ? [shellNote] : [])],
      });
      const held = known ? heldBy(tool) : null;
      if (known && held && held.vault === v.id && !held.gateway) {
        const again = agentPairing(v, held.pairing);
        again.scope = [...new Set(scope)];
        approve(again);
        edited(v);
        notes.push(`It was connected to this Vault already: its pairing “${again.name}” now has what you chose.`);
        return written(again, known.configPath);
      }
      const taken = new Set((v.agentPairings ?? []).map((p) => p.name));
      let pairingName = known ? known.name : (name ?? "").trim();
      for (let n = 2; known && taken.has(pairingName); n++) pairingName = `${known.name} ${n}`;
      const created = createPairing(id, pairingName, scope, false, false);
      const pairing = agentPairing(v, created.pairing.id);
      if (unattended) approve(pairing);
      if (!known) {
        edited(v);
        return {
          pairing: pairingView(pairing),
          configPath: null,
          linkTarget: null,
          backups: [],
          snippet: JSON.stringify({ mcpServers: { keefast: { command: "/usr/bin/keefast-agent", args: ["mcp"], env: { KEEFAST_AGENT_TOKEN: created.token } } } }, null, 2),
          shellFile: null,
          notes: [`Give the tool's shell KEEFAST_AGENT_TOKEN=${created.token} too, so keefast-agent run and store reach keefast.`],
        };
      }
      // The pairing whose token the config held is revoked as the real one is: an Agent
      // pairing only, said the same way.
      if (state.aiTools.has(tool)) {
        if (!held) {
          notes.push("It replaced a keefast server whose token no unlocked Vault has: if a locked Vault has its pairing, revoke it there.");
        } else if (held.gateway) {
          notes.push(`Its config held the token of the Gateway pairing “${held.pairingName}” of ${held.vaultName}: the config no longer has it, and the Gateway is still paired.`);
        } else {
          const before = vault(held.vault);
          before.agentPairings = before.agentPairings?.filter((p) => p.id !== held.pairing);
          edited(before);
          notes.push(`It replaced the Agent pairing “${held.pairingName}” of ${held.vaultName}, which is revoked.`);
        }
      }
      state.aiTools.set(tool, { vault: v.id, pairing: pairing.id });
      edited(v);
      return written(pairing, known.configPath);
    }),
    disconnectAiTool: command((id, tool, pairingId) => {
      const v = vault(id);
      if (tool === "other") throw new MockError("invalid", "keefast didn't write this tool's config: revoke its pairing instead.");
      agentPairing(v, pairingId);
      v.agentPairings = v.agentPairings?.filter((p) => p.id !== pairingId);
      const held = state.aiTools.get(tool);
      if (held?.vault === v.id && held.pairing === pairingId) state.aiTools.delete(tool);
      edited(v);
      return { left: [] };
    }),
    getEntryAgentAccess: command((id, entryId) => {
      const [v, e] = entryOf(id, entryId);
      const pairings = (v.agentPairings ?? []).filter((p) =>
        !p.gateway &&
        !inBin(v, e.group) &&
        !hiddenFromAgents(v, e) &&
        [p.group, ...p.scope].some((g) => v.groups.some((x) => x.id === g) && descendants(v, g).has(e.group)),
      );
      const decisions = (v.agentDecisions ?? [])
        .filter((d) => d.entry === e.id)
        .flatMap((d) => {
          const pairing = v.agentPairings?.find((p) => p.id === d.pairing);
          if (!pairing) return [];
          const neverRemembered = d.kind === "program" && isShellOrInterpreter(d.name);
          return [{ pairing: pairing.id, pairingName: pairing.name, kind: d.kind, name: d.name, allow: d.allow, neverRemembered }];
        })
        .sort(
          (a, b) =>
            a.pairingName.localeCompare(b.pairingName) ||
            (a.kind === b.kind ? 0 : a.kind === "program" ? -1 : 1) ||
            a.name.localeCompare(b.name),
        );
      const allowedHosts = [...(v.agentAllowedHosts?.[e.id] ?? [])];
      const agentsMayReveal = (v.agentsMayReveal ?? []).includes(e.id);
      const alwaysAsk = (v.agentAlwaysAsk ?? []).includes(e.id);
      return { pairings: pairings.map(pairingView), decisions, allowedHosts, agentsMayReveal, alwaysAsk };
    }),
    rememberAgentDecision: command((id, entryId, pairingId, kind, given, allow) => {
      const [v, e] = entryOf(id, entryId);
      if (!v.agentPairings?.some((p) => p.id === pairingId)) throw new MockError("invalid", "This Agent pairing was revoked.");
      let name: string;
      if (kind === "program") {
        name = programName(given.trim());
        if (!name) throw new MockError("invalid", "Name the program, such as gh.");
        if (isShellOrInterpreter(name)) {
          throw new MockError("invalid", `${name} can run any program, as a shell or interpreter does, so keefast asks every time it is used and never remembers an answer.`);
        }
      } else {
        const host = mockHost(given);
        if (!host || host.startsWith("*.")) throw new MockError("invalid", "Name the host, such as api.github.com.");
        name = host;
      }
      const decisions = (v.agentDecisions ??= []);
      const known = decisions.find((d) => d.entry === e.id && d.pairing === pairingId && d.kind === kind && d.name === name);
      if (known) known.allow = allow;
      else decisions.push({ entry: e.id, pairing: pairingId, kind, name, allow });
      edited(v);
      return null;
    }),
    forgetAgentDecision: command((id, entryId, pairingId, kind, name) => {
      const [v, e] = entryOf(id, entryId);
      v.agentDecisions = (v.agentDecisions ?? []).filter(
        (d) => !(d.entry === e.id && d.pairing === pairingId && d.kind === kind && d.name === name),
      );
      edited(v);
      return null;
    }),
    setEntryAllowedHosts: command((id, entryId, hosts) => {
      const [v, e] = entryOf(id, entryId);
      const kept: string[] = [];
      for (const given of hosts) {
        const host = mockHost(given);
        if (!host) {
          throw new MockError(
            "invalid",
            `${given} isn't a host: write a host name such as api.github.com, *. and a domain for its subdomains, or an IP address, without a port.`,
          );
        }
        if (!kept.includes(host)) kept.push(host);
      }
      (v.agentAllowedHosts ??= {})[e.id] = kept;
      edited(v);
      return kept;
    }),
    setEntryAgentsMayReveal: command((id, entryId, mayReveal) => {
      const [v, e] = entryOf(id, entryId);
      const others = (v.agentsMayReveal ?? []).filter((marked) => marked !== e.id);
      v.agentsMayReveal = mayReveal ? [...others, e.id] : others;
      edited(v);
      return null;
    }),
    setEntryAlwaysAsk: command((id, entryId, alwaysAsk) => {
      const [v, e] = entryOf(id, entryId);
      const others = (v.agentAlwaysAsk ?? []).filter((marked) => marked !== e.id);
      v.agentAlwaysAsk = alwaysAsk ? [...others, e.id] : others;
      edited(v);
      return null;
    }),
    getEntryHiddenFromAgents: command((id, entryId) => {
      const [v, e] = entryOf(id, entryId);
      return { marked: (v.hiddenFromAgents ?? []).includes(e.id), byGroup: inHiddenGroup(v, e.group) };
    }),
    setEntryHiddenFromAgents: command((id, entryId, hidden) => {
      const [v, e] = entryOf(id, entryId);
      markHiddenFromAgents(v, e.id, hidden);
      return null;
    }),
    setGroupHiddenFromAgents: command((id, groupId, hidden) => {
      const v = vault(id);
      group(v, groupId);
      markHiddenFromAgents(v, groupId, hidden);
      return null;
    }),
    dropboxStatus: command(() => ({ available: true, account: state.dropboxAccount, connecting: state.dropboxConnecting !== null })),
    dropboxConnect: command(async () => {
      // "Allowed in the browser" after a few seconds, unless stopped first.
      await new Promise<void>((resolve, reject) => {
        const timer = setTimeout(resolve, 4000);
        state.dropboxConnecting = () => {
          clearTimeout(timer);
          reject(new MockError("cancelled", "Connecting Dropbox was stopped."));
        };
      }).finally(() => (state.dropboxConnecting = null));
      state.dropboxAccount = { name: "Arthur Rezende", email: "arthur-er@protonmail.com" };
      // Saves kept on this machine meanwhile upload at once.
      for (const v of state.vaults) {
        if (!v.sync) continue;
        v.sync = "synced";
        v.trouble = null;
      }
      changed();
      return state.dropboxAccount;
    }),
    dropboxConnectAnother: command(async () => {
      // Signed in as someone else "in the browser"; the account from before stays if stopped.
      await new Promise<void>((resolve, reject) => {
        const timer = setTimeout(resolve, 4000);
        state.dropboxConnecting = () => {
          clearTimeout(timer);
          reject(new MockError("cancelled", "Connecting Dropbox was stopped."));
        };
      }).finally(() => (state.dropboxConnecting = null));
      state.dropboxAccount = { name: "Rezende Family", email: "family@rezende.dev" };
      return state.dropboxAccount;
    }),
    dropboxReopenConnectPage: command(() => null),
    dropboxCancelConnect: command(() => {
      state.dropboxConnecting?.();
      return null;
    }),
    dropboxDisconnect: command(() => {
      state.dropboxAccount = null;
      // Dropbox Vaults stay open, saving to the local cache until Dropbox is connected again.
      for (const v of state.vaults) if (v.sync) v.sync = "offline";
      changed();
      return null;
    }),
    dropboxListFolder: command(async (path: string) => {
      if (!state.dropboxAccount) throw new MockError("dropbox", "Dropbox no longer lets keefast in. Connect your account again.");
      await new Promise((resolve) => setTimeout(resolve, 250));
      const items = DROPBOX_TREE[path.toLowerCase()];
      if (!items) throw new MockError("dropbox", "That is no longer in Dropbox.");
      return items.map(([name, modified, size]) => {
        const isFolder = modified === undefined;
        return {
          name,
          path: `${path}/${name}`,
          isFolder,
          size: isFolder ? null : size!,
          modified: isFolder ? null : Date.parse(modified) / 1000,
          location: { provider: "dropbox" as const, path: `${path}/${name}` },
        };
      });
    }),
    approvePairing: command((id, name) => {
      const pending = state.pendingPairing;
      if (!pending || pending.id !== id) return null;
      requireName(name);
      const v = vault(pending.vault);
      if (v.pairings.some((p) => p.name === name.trim())) throw new MockError("invalid", "This Vault already has a browser with this name.");
      v.pairings.push({ name: name.trim(), created: now(), lastUsed: null });
      state.pendingPairing = null;
      edited(v);
      return null;
    }),
    denyPairing: command((id) => {
      if (state.pendingPairing?.id === id) state.pendingPairing = null;
      changed();
      return null;
    }),
    getAgentHosts: command(() => structuredClone(state.agentHosts)),
    getAgentActivity: command((host) => {
      const found = state.agentHosts.find((h) => h.id === host);
      if (!found) throw new MockError("notFound", "That Agent host is gone.");
      if (found.state === "disconnected") throw new MockError("unavailable", "The Agent host couldn't be reached, so its Activity can't be shown.");
      return mockActivity();
    }),
    getVaultAgentActivity: command((vault) => {
      if (!state.vaults.some((v) => v.id === vault)) throw new MockError("notFound", "That Vault isn't open.");
      return mockActivity();
    }),
    addAgentHost: command((name, url, token, certificate) => {
      const address = url.trim().replace(/\/+$/, "");
      if (token.trim().startsWith("kfa_"))
        throw new MockError("invalid", "That is an Agent pairing's token. Pair this desktop on the host with `keefast-agent pairing approver <name>`, and paste the token it prints.");
      if (!token.trim().startsWith("kfapprover_")) throw new MockError("invalid", "An Approver's token starts with kfapprover_: get one on the host with `keefast-agent pairing approver <name>`.");
      if (!/^https:\/\/.+/.test(address) && !/^http:\/\/(localhost|127\.|\[::1\])/.test(address))
        throw new MockError("invalid", "An Agent host on another machine needs an https:// address.");
      if (state.agentHosts.some((h) => h.url === address)) throw new MockError("conflict", "keefast is an Approver for that Agent host already.");
      if (certificate !== null && certificate.trim() !== "" && !certificate.includes("-----BEGIN CERTIFICATE-----"))
        throw new MockError("invalid", "keefast can't use that certificate: that isn't a certificate: give the host's certificate, or its CA's, as PEM (-----BEGIN CERTIFICATE-----).");
      const trustsOwnCertificate = certificate !== null && certificate.trim() !== "";
      const host: AgentHostView = { id: `h${state.nextId++}`, name: name.trim() || address.replace(/^https?:\/\//, "").split("/")[0]!, url: address, trustsOwnCertificate, state: "connecting", problem: null };
      state.agentHosts.push(host);
      changed();
      // "Connects" a moment later, as the real one does.
      setTimeout(() => {
        host.state = "connected";
        changed();
      }, 600);
      return structuredClone(host);
    }),
    removeAgentHost: command((id) => {
      state.agentHosts = state.agentHosts.filter((h) => h.id !== id);
      state.agentPrompts = state.agentPrompts.filter((p) => p.host !== id);
      state.agentConsents = state.agentConsents.filter((c) => c.host !== id);
      changed();
      return null;
    }),
    answerAgentPrompt: command((host, id) => {
      const before = state.agentPrompts.length;
      state.agentPrompts = state.agentPrompts.filter((p) => !(p.host === host && p.id === id));
      changed();
      if (state.agentPrompts.length === before) throw new MockError("conflict", "Another Approver answered first, or the request timed out.");
      return null;
    }),
    answerAgentPairingRequest: command((host, id, approve, code, name) => {
      const request = state.agentPairingRequests.find((r) => r.host === host && r.id === id);
      if (!request) throw new MockError("conflict", "That request was answered already, or it expired: run keefast-agent connect again.");
      // As the host does: approving takes the request's own code, which the app sends itself for
      // a request it started; five wrong ones deny it.
      const typed = request.startedHere ? request.code : code;
      if (approve && normaliseCode(typed) !== normaliseCode(request.code)) {
        request.wrongCodes += 1;
        if (request.wrongCodes < 5) throw new MockError("wrongCode", "That isn't the code keefast-agent connect printed: type the code it printed.");
        state.agentPairingRequests = state.agentPairingRequests.filter((r) => r !== request);
        changed();
        throw new MockError("conflict", "The code was typed wrong too many times, so keefast denied the request: run keefast-agent connect again.");
      }
      state.agentPairingRequests = state.agentPairingRequests.filter((r) => r !== request);
      state.requested.get(id)?.settle(approve ? name.trim() || request.name : null);
      changed();
      return null;
    }),
    requestAiToolPairing: command((host, tool, name) => {
      const known = state.agentHosts.find((h) => h.id === host);
      if (!known) throw new MockError("notFound", "That Agent host is gone.");
      if (tool === "other" || tool === "claudeDesktop")
        throw new MockError("invalid", "That tool can't reach an Agent host on another machine: connect it to a Vault on this computer instead.");
      if (known.state !== "connected") throw new MockError("unavailable", `No Approver is online to approve a pairing on ${known.name}: try again once one is.`);
      const toolName = AI_TOOLS.find((t) => t.tool === tool)?.name ?? "the tool";
      const id = `r${state.nextId++}`;
      // The host's Vault: the mock's one with an Agent group.
      const v = readable().find((x) => x.agentGroup) ?? readable()[0];
      const request = {
        id,
        host,
        hostName: known.name,
        code: "KQ7M-X2PD",
        tool,
        toolName,
        name: name.trim() || toolName,
        source: "100.64.0.12",
        groups: v ? scopeGroups(v) : [],
        agentGroup: v?.agentGroup ?? null,
        hiddenGroups: v ? markedHidden(v) : [],
        expires: Date.now() / 1000 + 60,
        startedHere: true,
        wrongCodes: 0,
      };
      state.requested.set(id, { tool, hostName: known.name, settle: () => {} });
      // This desktop is one of the host's Approvers: the request comes to it too.
      state.agentPairingRequests.push(request);
      changed();
      return { request: id, hostName: known.name, code: request.code, secondsLeft: 60 };
    }),
    finishAiToolPairing: command((id) => {
      const requested = state.requested.get(id);
      if (!requested) throw new MockError("notFound", "That pairing request is over: connect again.");
      return new Promise<ConnectedRemoteAiTool>((resolve, reject) => {
        requested.settle = (approved) => {
          state.requested.delete(id);
          if (approved === null) reject(new MockError("cancelled", "The pairing request was denied on the Approver, or its code was typed wrong too many times. Nothing was written."));
          else
            resolve({
              pairingName: approved,
              hostName: requested.hostName,
              configPath: AI_TOOLS.find((t) => t.tool === requested.tool)?.configPath ?? "",
              linkTarget: null,
              backups: [],
              shellFile: SHELL_FILES[requested.tool] ?? null,
              notes: [],
            });
        };
      });
    }),
    cancelAiToolPairing: command((id) => {
      state.agentPairingRequests = state.agentPairingRequests.filter((r) => r.id !== id);
      state.requested.get(id)?.settle(null);
      changed();
      return null;
    }),
    answerAgentConsent: command((host, id, approve, code, name) => {
      const consent = state.agentConsents.find((c) => c.host === host && c.id === id);
      if (!consent) throw new MockError("conflict", "That request was answered already, or it expired: connect again from the MCP client.");
      if (approve && code !== MOCK_CONSENT_CODE) throw new MockError("invalid", "That isn't the code the consent page shows.");
      if (approve && !consent.pairedAs && name.trim() === "") throw new MockError("invalid", "An Agent pairing needs a name.");
      state.agentConsents = state.agentConsents.filter((c) => c !== consent);
      changed();
      return null;
    }),
    answerAccess: command((id, allow, remember) => {
      const pending = state.pendingAccess;
      if (!pending || pending.id !== id) return null;
      state.pendingAccess = null;
      if (remember) {
        for (const [vaultId, entryId] of pending.entries) {
          const e = state.vaults.find((v) => v.id === vaultId)?.entries.find((x) => x.id === entryId);
          for (const host of [pending.site, pending.formSite]) if (host) e?.access.push({ host, allowed: allow });
        }
      }
      changed();
      return null;
    }),
    saveLogin: command((id, target: LoginTarget, edits: LoginEdits) => {
      const pending = state.pendingLogin;
      if (!pending || pending.id !== id) throw notFound();
      const v = vault(target.vault);
      // As the backend: the username the user gave it, and a new Entry's title, or the site's.
      const username = edits.username ?? pending.username;
      const title = edits.title?.trim() || pending.site;
      if (target.kind === "update") {
        const e = v.entries.find((x) => x.id === target.entry);
        if (!e) throw notFound();
        keepHistory(e);
        // A login without a username keeps the Entry's.
        Object.assign(e, { username: username || e.username, password: pending.password });
      } else {
        let groupId = target.group;
        if (groupId === null) {
          groupId = v.browserGroup ?? `g${state.nextId++}`;
          if (!v.browserGroup) {
            v.groups.push({ id: groupId, name: "Browser", parent: v.groups.find((g) => g.parent === null)!.id });
            v.browserGroup = groupId;
          }
        }
        if (inBin(v, groupId)) throw new MockError("invalid", "Entries from the browser can't be saved in the Recycle Bin.");
        v.entries.push({
          id: `n${state.nextId++}`, title, brand: "", username, password: pending.password,
          url: `https://${pending.site}`, notes: "", tags: [], color: null, icon: { kind: "standard", number: 1 }, totp: null,
          attachments: [], fields: [], expires: null, created: now(), modified: now(), group: groupId, previousGroup: null, history: [], access: [],
        });
      }
      state.pendingLogin = null;
      edited(v);
      return null;
    }),
    cancelLogin: command((id) => {
      if (state.pendingLogin?.id === id) state.pendingLogin = null;
      changed();
      return null;
    }),
  };

  function parseTotp(setup: TotpSetup): MockTotp {
    const text = setup.secretOrUri.trim();
    if (!text) throw new MockError("invalid", "Enter the secret key or otpauth:// URI.");
    if (/^otpauth:\/\//i.test(text)) {
      let url: URL;
      try {
        url = new URL(text);
      } catch {
        throw new MockError("invalid", "This isn't an otpauth://totp/ URI.");
      }
      if (url.host.toLowerCase() !== "totp") throw new MockError("invalid", "This isn't an otpauth://totp/ URI.");
      const secret = url.searchParams.get("secret");
      if (!secret) throw new MockError("invalid", "Enter the secret key or otpauth:// URI.");
      const algorithm = (url.searchParams.get("algorithm") ?? "sha1").toLowerCase().replace("-", "");
      return {
        secret,
        algorithm: algorithm === "sha256" || algorithm === "sha512" ? algorithm : "sha1",
        digits: Number(url.searchParams.get("digits") ?? 6),
        period: Number(url.searchParams.get("period") ?? 30),
      };
    }
    if (!/^[A-Za-z2-7\s-]+=*$/.test(text)) {
      throw new MockError("invalid", "The secret key isn't valid: use the letters A–Z and digits 2–7.");
    }
    const digits = setup.digits.trim() ? Number(setup.digits) : 6;
    const period = setup.period.trim() ? Number(setup.period) : 30;
    if (!Number.isInteger(digits) || digits < 1 || digits > 10) throw new MockError("invalid", "A code has 1 to 10 digits.");
    if (!Number.isInteger(period) || period < 1 || period > 86400) throw new MockError("invalid", "The period is 1 to 86400 seconds.");
    return { secret: text.replace(/[\s-]/g, "").toUpperCase(), algorithm: setup.algorithm, digits, period };
  }

  const events = Object.fromEntries(
    (["workspaceChanged", "mergeNotice", "browserRequest", "clipboardCleared", "saveFailed", "launched", "filesOffered", "updateState", "filesDragged", "filesDropped"] as const).map((name) => [
      name,
      {
        listen: async (callback: (event: { payload: never }) => void) => {
          const set = listeners.get(name) ?? new Set();
          set.add(callback);
          listeners.set(name, set);
          return () => set.delete(callback);
        },
      },
    ]),
  ) as unknown as Events;

  /** Pairs an Agent, or a Gateway, with its own subgroup of the Agent group by its name. */
  function createPairing(id: number, name: string, scope: string[], canCreate: boolean, gateway: boolean) {
    const v = vault(id);
    const trimmed = name.trim();
    if (!trimmed) throw new MockError("invalid", "Give this Agent a name.");
    if (trimmed.includes("/")) throw new MockError("invalid", "An Agent's name can't have a / in it: it names its subgroup.");
    if (!v.agentGroup) throw new MockError("invalid", "Choose the Agent group before pairing an Agent.");
    const pairings = (v.agentPairings ??= []);
    if (pairings.some((p) => p.name === trimmed)) throw new MockError("invalid", "This Vault already has a pairing with this name.");
    let own = v.groups.find((g) => g.parent === v.agentGroup && g.name === trimmed);
    if (!own) {
      own = { id: `g${state.nextId++}`, name: trimmed, parent: v.agentGroup };
      v.groups.push(own);
    }
    const pairing = { id: `ap${state.nextId++}`, name: trimmed, group: own.id, scope: [...new Set(scope)], canCreate, ...(gateway ? { gateway } : {}) };
    pairings.push(pairing);
    edited(v);
    const token = `kfa_${Array.from(crypto.getRandomValues(new Uint8Array(24)), (b) => b.toString(16).padStart(2, "0")).join("")}`;
    return { pairing: pairingView(pairing), token };
  }

  /** The pairing, in an unlocked Vault, whose token `tool`'s config "holds", if any. */
  function heldBy(tool: AiTool): HeldBy | null {
    const held = state.aiTools.get(tool);
    const owner = held && state.vaults.find((candidate) => candidate.id === held.vault && !candidate.locked);
    const pairing = owner?.agentPairings?.find((p) => p.id === held?.pairing);
    return owner && pairing ? { vault: owner.id, vaultName: owner.name, pairing: pairing.id, pairingName: pairing.name, gateway: pairing.gateway ?? false } : null;
  }

  /** The Agent pairing `pairingId`, still paired. */
  function agentPairing(v: MockVault, pairingId: string) {
    const pairing = v.agentPairings?.find((p) => p.id === pairingId && !p.gateway);
    if (!pairing) throw new MockError("invalid", "This Agent pairing was revoked.");
    return pairing;
  }

  /** The Groups `pairing` reaches: its own subgroup while in the Agent group, the Groups it was
   * given, and everything inside them, never the Recycle Bin. */
  function reachedGroups(v: MockVault, pairing: MockAgentPairing): Set<string> {
    const reached = new Set<string>();
    const walk = (g: MockGroup, inherited: boolean, inAgentGroup: boolean) => {
      if (g.id === v.recycleBin) return;
      const reads = inherited || pairing.scope.includes(g.id) || (inAgentGroup && g.id === pairing.group);
      if (reads) reached.add(g.id);
      for (const child of v.groups.filter((c) => c.parent === g.id)) walk(child, reads, inAgentGroup || g.id === v.agentGroup);
    };
    const root = v.groups.find((g) => g.parent === null);
    if (root) walk(root, false, false);
    return reached;
  }

  /** A pairing as the app shows it, without its kind: Gateways are listed apart. */
  function pairingView(pairing: MockAgentPairing) {
    return {
      id: pairing.id,
      name: pairing.name,
      group: pairing.group,
      scope: [...pairing.scope],
      canCreate: pairing.canCreate,
      mayWriteInScope: pairing.mayWriteInScope ?? false,
    };
  }

  /** Whether the Group `groupId`, or one above it, is marked Hidden from Agents. */
  function inHiddenGroup(v: MockVault, groupId: string): boolean {
    const marked = v.hiddenFromAgents ?? [];
    for (let at = v.groups.find((g) => g.id === groupId); at; at = v.groups.find((g) => g.id === at!.parent)) {
      if (marked.includes(at.id)) return true;
    }
    return false;
  }

  /** Of `groups`, a pairing's own subgroup and its scope, those Unattended puts a Standing
   * approval on, as `unattended_scope` does: none Hidden from Agents, and none inside another of
   * them, since the nearest counts. */
  function unattendedGroups(v: MockVault, groups: string[]): string[] {
    const kept = [...new Set(groups)].filter((group) => !inHiddenGroup(v, group));
    const above = (group: string) => {
      const out: string[] = [];
      for (let at = v.groups.find((g) => g.id === group)?.parent; at; at = v.groups.find((g) => g.id === at)?.parent) out.push(at);
      return out;
    };
    return kept.filter((group) => !above(group).some((up) => kept.includes(up)));
  }

  /** Whether the Entry `e` is Hidden from Agents: marked, or in a Group that is. */
  /** The Groups of `v` marked Hidden from Agents, as Agent settings and a pairing request list them. */
  function markedHidden(v: MockVault): string[] {
    return scopeGroups(v)
      .map((g) => g.id)
      .filter((g) => (v.hiddenFromAgents ?? []).includes(g));
  }

  function hiddenFromAgents(v: MockVault, e: { id: string; group: string }): boolean {
    return (v.hiddenFromAgents ?? []).includes(e.id) || inHiddenGroup(v, e.group);
  }

  function markHiddenFromAgents(v: MockVault, id: string, hidden: boolean) {
    const others = (v.hiddenFromAgents ?? []).filter((marked) => marked !== id);
    v.hiddenFromAgents = hidden ? [...others, id] : others;
    edited(v);
  }

  /** Every Group outside the Recycle Bin, in tree order from the root Group, with its path from
   * the root, as a Pairing scope picks them. */
  function scopeGroups(v: MockVault) {
    const out: { id: string; name: string; path: string; depth: number }[] = [];
    const walk = (g: MockGroup, path: string, depth: number) => {
      if (g.id === v.recycleBin) return;
      out.push({ id: g.id, name: g.name, path, depth });
      for (const child of v.groups.filter((c) => c.parent === g.id)) walk(child, path === "" ? child.name : `${path}/${child.name}`, depth + 1);
    };
    const root = v.groups.find((g) => g.parent === null);
    if (root) walk(root, "", 0);
    return out;
  }

  /** The build server's audit log, newest first: an Agent's run, http_request, create and denied
   * reveal, and a Gateway's resolves and writes with whom it said they were for. */
  function mockActivity(): AgentActivityRecord[] {
    const now = Math.floor(Date.now() / 1000);
    const at = (minutesAgo: number) => now - minutesAgo * 60;
    const base = {
      pairing: "claude",
      kind: "agent",
      entryUuid: "e1",
      program: null,
      method: null,
      httpHost: null,
      field: null,
      reason: null,
      decidedBy: null,
      claimedFor: null,
      tool: null,
      source: null,
      approver: null,
    } as const;
    const request = { ...base, pairing: "Cursor", entryUuid: null, entryTitle: null, tool: "cursor", source: "100.64.0.12" } as const;
    const gateway = { ...base, pairing: "agentes-chat", kind: "gateway" } as const;
    return [
      { ...gateway, time: at(1), action: "resolve", entryTitle: "Vercel", outcome: "allowed", decidedBy: "standingApproval", claimedFor: { agent: "deployer", person: "arthur", run: "run_8f2c" } },
      { ...gateway, time: at(1), action: "resolve", entryTitle: "Bank", outcome: "allowed", reason: "allowed once at a prompt", decidedBy: "alwaysAsk", claimedFor: { agent: "accountant", person: null, run: "run_8f30" } },
      { ...base, time: at(1), action: "use", entryTitle: "prod-db-01", program: "psql", outcome: "allowed", decidedBy: "standingApproval" },
      { ...base, time: at(2), action: "reveal", entryTitle: "Wallet seed", field: "password", outcome: "denied", reason: "denied once at a prompt", decidedBy: "prompt" },
      { ...base, time: at(3), action: "http_request", entryTitle: "Cloudflare", method: "GET", httpHost: "api.cloudflare.com", outcome: "allowed", decidedBy: "standingApproval" },
      { ...gateway, time: at(5), action: "update_login", entryTitle: "Linear", outcome: "allowed", claimedFor: { agent: "researcher", person: null, run: null } },
      { ...gateway, time: at(6), action: "create_login", entryTitle: "Hacker News", outcome: "allowed", claimedFor: { agent: "researcher", person: "arthur", run: null } },
      { ...gateway, time: at(7), action: "resolve", entryUuid: null, entryTitle: null, outcome: "denied", reason: "not found" },
      { ...base, time: at(9), action: "create", entryTitle: "Fly.io deploy", outcome: "allowed" },
      { ...base, pairing: "", entryUuid: null, entryTitle: null, time: at(8), action: "pairing_request", outcome: "denied", reason: "3 pairing requests refused or left unanswered" },
      { ...request, time: at(10), action: "pair", outcome: "allowed", approver: "laptop" },
      { ...request, time: at(11), action: "pairing_request", outcome: "allowed", reason: "approved by an Approver", approver: "laptop" },
      { ...base, time: at(14), action: "http_request", entryTitle: "deploy token", method: "GET", httpHost: "api.github.com", outcome: "allowed", reason: "allowed once at a prompt", decidedBy: "prompt" },
      { ...base, time: at(15), action: "use", entryTitle: "deploy token", program: "gh", outcome: "allowed", reason: "allowed and remembered at a prompt", decidedBy: "prompt" },
      { ...base, time: at(20), action: "use", entryTitle: "deploy token", program: "gh", outcome: "allowed", decidedBy: "agentAccessDecision" },
      { ...base, pairing: "codex", time: at(40), action: "use", entryTitle: "publish", program: "bash", outcome: "denied", reason: "nobody answered the prompt in time", decidedBy: "prompt" },
      { ...base, time: at(41), action: "list", entryUuid: null, entryTitle: null, outcome: "allowed" },
    ];
  }

  /** Two Agent hosts: one connected, one that can't be reached. */
  function mockAgentHosts() {
    if (state.agentHosts.length > 0) return;
    state.agentHosts = [
      { id: "h-build", name: "Build server", url: "https://build.tail4e2a.ts.net:7807", trustsOwnCertificate: false, state: "connected", problem: null },
      {
        id: "h-home",
        name: "Home lab",
        url: "https://keefast.home.example:7807",
        trustsOwnCertificate: true,
        state: "disconnected",
        problem: "can't reach https://keefast.home.example:7807: Connection refused",
      },
    ];
  }

  /** A prompt from the build server, denied by itself after a minute as the host would. A
   * Gateway's resolve, `["resolve", reference]`, comes from agentes-chat, for whom it claims,
   * and waits 45 seconds, as a gateway's resolve does. */
  function agentPrompt(
    command: string[],
    reference: string,
    title: string,
    httpHost: string | null = null,
    alwaysAsk = false,
    write: PendingWrite | null = null,
  ) {
    mockAgentHosts();
    const program = httpHost ?? command[0]!;
    const reveal = program === "reveal_secret";
    const resolve = program === "resolve";
    const gateway = resolve || write?.action === "update_login" || write?.action === "create_login";
    const prompt = {
      id: `p${state.nextId++}`,
      host: "h-build",
      hostName: "Build server",
      pairing: gateway ? "agentes-chat" : "claude",
      entryTitle: title,
      reference,
      program,
      command,
      canRemember: !write && !alwaysAsk && !reveal && !resolve && (httpHost !== null || !isShellOrInterpreter(program)),
      httpHost,
      reveal,
      alwaysAsk: alwaysAsk || resolve,
      write,
      resolve,
      claimedFor: gateway ? { agent: "accountant (agt_5d1e)", person: "Arthur (usr_0c4a)", run: "run_8f30" } : null,
      expires: Date.now() / 1000 + (gateway ? 45 : 60),
    };
    state.agentPrompts.push(prompt);
    setTimeout(
      () => {
        state.agentPrompts = state.agentPrompts.filter((p) => p.id !== prompt.id);
        changed();
      },
      gateway ? 45_000 : 60_000,
    );
  }

  /** An MCP client asking the build server to pair by OAuth, forgotten after ten minutes. */
  function agentConsent(pairedAs: string | null) {
    mockAgentHosts();
    const consent = {
      id: `c${state.nextId++}`,
      host: "h-build",
      hostName: "Build server",
      client: "Executor",
      redirect: "executor.sh",
      subgroups: ["shared", "deploy"],
      pairedAs,
      expires: Date.now() / 1000 + 600,
    };
    state.agentConsents.push(consent);
    setTimeout(() => {
      state.agentConsents = state.agentConsents.filter((c) => c.id !== consent.id);
      changed();
    }, 600_000);
  }

  /** The pairing request to show: the oldest this desktop made, else the oldest. */
  function frontPairingRequest(): PendingAgentPairingRequest | null {
    const front = state.agentPairingRequests.find((r) => r.startedHere) ?? state.agentPairingRequests[0];
    if (!front) return null;
    const { code: _code, wrongCodes: _wrongCodes, ...shown } = front;
    return { ...shown, more: state.agentPairingRequests.length - 1 };
  }

  /** Cursor on another machine asking the build server for an Agent pairing, forgotten after a
   * minute, as the host's Approver timeout. */
  function agentPairingRequest(claims = { code: "W4TN-8HRC", tool: "cursor", toolName: "Cursor", source: "100.64.0.12" }) {
    mockAgentHosts();
    // The host's Vault: the mock's one with an Agent group.
    const v = readable().find((x) => x.agentGroup) ?? readable()[0];
    const request = {
      id: `r${state.nextId++}`,
      host: "h-build",
      hostName: "Build server",
      code: claims.code,
      tool: claims.tool,
      toolName: claims.toolName,
      name: claims.toolName,
      source: claims.source,
      groups: v ? scopeGroups(v) : [],
      agentGroup: v?.agentGroup ?? null,
      hiddenGroups: v ? markedHidden(v) : [],
      expires: Date.now() / 1000 + 60,
      startedHere: false,
      wrongCodes: 0,
    };
    state.agentPairingRequests.push(request);
    setTimeout(() => {
      state.agentPairingRequests = state.agentPairingRequests.filter((r) => r.id !== request.id);
      changed();
    }, 60_000);
  }

  function setUpdates(status: UpdateState["status"]) {
    state.updates = { ...state.updates, status };
    emit("updateState", structuredClone(state.updates));
  }

  function simulate(scene: MockScene) {
    if ((PLUGIN_SCENES as readonly string[]).includes(scene)) {
      plugins.simulate(scene as PluginScene);
      changed();
      return;
    }
    const open = readable();
    const first = open[0];
    switch (scene) {
      case "agentHosts":
        mockAgentHosts();
        break;
      case "agentPrompt":
        agentPrompt(["gh", "pr", "create", "--title", "Fix the login redirect", "--body", "Closes #212"], "Agents/claude/GitHub/deploy token#password", "deploy token");
        break;
      case "agentPrompt-shell":
        agentPrompt(["bash", "-c", "curl -fsS -H \"Authorization: Bearer $NPM_TOKEN\" https://registry.npmjs.org/-/whoami"], "npm/publish#password", "publish");
        break;
      case "agentConsent":
        agentConsent(null);
        break;
      case "agentConsent-again":
        agentConsent("executor");
        break;
      case "agentPairingRequest":
        agentPairingRequest();
        break;
      case "agentPairingRequest-stranger":
        // The stranger's first: the dialog shows the oldest.
        agentPairingRequest({ code: "Q3VB-7KMZ", tool: "claude-code", toolName: "Claude Code", source: "203.0.113.9" });
        agentPairingRequest();
        break;
      case "agentDecisions-old": {
        // Decisions remembered for Cloudflare by a keefast that didn't yet know `cargo` and `just`
        // as programs that run any program: the allow no longer applies, the deny still holds.
        const work = vault(1);
        work.agentPairings?.find((p) => p.id === "ap-claude")?.scope.push("infra");
        work.agentDecisions = [
          { entry: "w2", pairing: "ap-claude", kind: "program", name: "cargo", allow: true },
          { entry: "w2", pairing: "ap-claude", kind: "program", name: "just", allow: false },
          { entry: "w2", pairing: "ap-claude", kind: "program", name: "wrangler", allow: true },
          { entry: "w2", pairing: "ap-claude", kind: "host", name: "api.cloudflare.com", allow: true },
        ];
        break;
      }
      case "agentPrompt-http":
        agentPrompt(
          ["POST", "https://api.github.com/repos/acme/web/issues/212/comments"],
          "Agents/claude/GitHub/deploy token#password",
          "deploy token",
          "api.github.com",
        );
        break;
      case "agentPrompt-reveal":
        agentPrompt(["reveal_secret", "Agents/claude/deploy/Wallet seed#password"], "Agents/claude/deploy/Wallet seed#password", "Wallet seed");
        break;
      case "agentPrompt-alwaysAsk":
        agentPrompt(["gh", "release", "create", "v2.4.0"], "Agents/claude/deploy token#password", "deploy token", null, true);
        break;
      case "agentPrompt-write":
        // A change to an Entry outside the pairing's own subgroup, which only "May write in its
        // scope" allows, and only at a prompt without a Standing approval on its Group.
        agentPrompt(["store", "Infrastructure/Cloudflare"], "Infrastructure/Cloudflare", "Cloudflare", null, false, {
          action: "store",
          fields: ["password"],
          newIn: null,
          dropsVersions: 0,
          losesReplaced: false,
        });
        break;
      case "agentPrompt-write-history":
        // A Gateway's change under the Standing approval its Groups carry, which asks all the same
        // since keeping the version it replaces would push the user's oldest one out of history.
        agentPrompt(["update_login", "Infrastructure/Cloudflare"], "Infrastructure/Cloudflare", "Cloudflare", null, false, {
          action: "update_login",
          fields: ["username", "password"],
          newIn: null,
          dropsVersions: 1,
          losesReplaced: false,
        });
        break;
      case "agentPrompt-write-lost":
        // A change to an Entry bigger than the Vault's history holds: the version it replaces
        // can't be kept, so nothing in the history undoes it, and three earlier versions go too.
        agentPrompt(["store", "Infrastructure/Cloudflare"], "Infrastructure/Cloudflare", "Cloudflare", null, false, {
          action: "store",
          fields: ["password"],
          newIn: null,
          dropsVersions: 3,
          losesReplaced: true,
        });
        break;
      case "agentPrompt-create":
        agentPrompt(["create_entry", "Infrastructure/Fly.io deploy"], "Infrastructure/Fly.io deploy", "Fly.io deploy", null, false, {
          action: "create",
          fields: ["title", "username", "password", "url", "Region", "Deploy hook"],
          newIn: "Infrastructure",
          dropsVersions: 0,
          losesReplaced: false,
        });
        break;
      case "agentPrompt-resolve":
        agentPrompt(["resolve", "Finance/Bank#password"], "Finance/Bank#password", "Bank");
        break;
      case "agentPrompt-many":
        agentPrompt(["gh", "release", "create", "v2.4.0"], "Agents/claude/GitHub/deploy token#password", "deploy token");
        agentPrompt(["npm", "publish", "--access", "public"], "npm/publish#password", "publish");
        break;
      case "pairing":
        if (!first) return;
        state.pendingPairing = { id: state.nextId++, vault: first.id };
        emit("browserRequest", { kind: "pairing" });
        break;
      case "access": {
        state.pendingAccess = {
          id: state.nextId++,
          site: "github.com",
          formSite: null,
          entries: entriesFor("github.com"),
          asked: Math.floor(Date.now() / 1000),
        };
        emit("browserRequest", { kind: "access" });
        break;
      }
      case "access-form": {
        // A page whose login form sends what is filled to another host.
        state.pendingAccess = {
          id: state.nextId++,
          site: "github.com",
          formSite: "auth.github-login.net",
          entries: entriesFor("github.com"),
          asked: Math.floor(Date.now() / 1000),
        };
        emit("browserRequest", { kind: "access" });
        break;
      }
      case "login":
        // The prototype's story: a new password for Linear, which Work has an Entry for.
        state.pendingLogin = {
          id: state.nextId++,
          site: "linear.app",
          username: "arthur@rezende.dev",
          password: "L1near!Issues-2026",
          entries: entriesFor("linear.app", "arthur@rezende.dev"),
          asked: Math.floor(Date.now() / 1000),
        };
        emit("browserRequest", { kind: "login" });
        break;
      case "lockUnsaved":
        if (!first) return;
        first.unsaved = true;
        state.pendingLock = { vault: first.id, canCancel: true, closing: false };
        break;
      case "closeUnsaved":
        // Close Vault on a Vault with unsaved changes asks as Lock does.
        if (!first) return;
        first.unsaved = true;
        state.pendingLock = { vault: first.id, canCancel: true, closing: true };
        break;
      case "keyFileRemembered": {
        // Personal unlocked with a Key file, then locked: its card offers the Key file again.
        const personal = state.vaults[0];
        if (!personal) return;
        state.keyFiles.set(personal.location.path, "/media/usb/Personal.keyx");
        for (const recent of state.recents) state.keyFiles.set(recent.path, "/media/usb/Old.keyx");
        personal.locked = true;
        state.view = { scope: { kind: "vault", vault: personal.id }, entry: null };
        break;
      }
      case "drop-vault":
        // A Vault file and its Key file dropped on the window: offered as a launch's is.
        state.launch = { vaultFile: { provider: "local", path: "/home/me/Downloads/Dropped.kdbx" }, keyFile: "/home/me/Downloads/Dropped.keyx", number: state.launch.number + 1 };
        emit("launched", {});
        break;
      case "drop-keyFile":
        emit("filesOffered", { keyFile: "/media/usb/Dropped.keyx", pluginPackage: null });
        break;
      case "drop-plugin":
        emit("filesOffered", { keyFile: null, pluginPackage: "/home/me/Downloads/iban.kfplugin" });
        break;
      case "quitUnsaved":
        if (!first) return;
        first.unsaved = true;
        state.quitAsked = true;
        break;
      case "merge": {
        if (!first) return;
        // Changes the Entry selected (else the first), as a change made elsewhere would.
        const selected = state.view.entry;
        const merged = (selected && vault(selected.vault).entries.find((e) => e.id === selected.entry)) ?? first.entries[0];
        if (merged) {
          keepHistory(merged);
          merged.username = `${merged.username || "someone"}.elsewhere`;
          merged.modified += 60;
        }
        emit("mergeNotice", {
          vault: first.id,
          vaultName: first.name,
          message: `Merged changes made elsewhere into ${first.name}: 1 Entry updated, 2 Entries added`,
        });
        break;
      }
      case "saveFailed":
        if (!first) return;
        first.saveFailed = true;
        emit("saveFailed", {
          vault: first.id,
          vaultName: first.name,
          message: "The Vault could not be saved.",
        });
        break;
      case "unlocked-none":
        for (const v of state.vaults) v.locked = true;
        state.view = { scope: { kind: "allVaults" }, entry: null };
        break;
      case "dropbox-disconnected":
        state.dropboxAccount = null;
        break;
      case "sync-offline":
      case "sync-error":
        for (const v of state.vaults) {
          if (!v.sync) continue;
          v.sync = scene === "sync-offline" ? "offline" : "error";
          v.trouble = scene === "sync-offline" ? { reason: "The Vault file can't be reached. Check your connection.", reconnect: false } : { reason: "Your Dropbox is full.", reconnect: false };
        }
        break;
      case "sync-revoked":
        for (const v of state.vaults) {
          if (!v.sync) continue;
          v.sync = "offline";
          v.trouble = { reason: "Dropbox no longer lets keefast in.", reconnect: true };
        }
        break;
      case "unwatched":
        for (const v of state.vaults) {
          if (v.sync) continue;
          v.unwatched = "keefast isn't told when the Vault file changes elsewhere: the OS can't watch its folder, as on some network drives.";
        }
        break;
      case "browserError":
        state.browserHosts = "failed";
        break;
      case "browserNone":
        state.browserHosts = "none";
        break;
      case "browserServed":
        state.browserHosts = "served";
        break;
      case "configError":
        state.configError = "could not write ~/.config/keefast/config.json: Permission denied (os error 13)";
        break;
      case "noTray":
        state.trayAvailable = false;
        break;
      case "launched":
        // keefast was launched again, naming a Vault file (ADR 0013).
        state.launch = { vaultFile: { provider: "local", path: "/home/me/Documents/launched.kdbx" }, keyFile: null, number: state.launch.number + 1 };
        emit("launched", {});
        break;
      case "updates-asked":
        state.settings.checkForUpdates = true;
        break;
      case "update-available":
      case "update-manual":
        state.settings.checkForUpdates = true;
        state.release = "0.2.0";
        state.updates.installsUpdates = scene === "update-available";
        setUpdates({ kind: "available", update: mockRelease(state.release) });
        break;
      case "update-failed":
        state.settings.checkForUpdates = true;
        state.release = "0.2.0";
        setUpdates({ kind: "failed", message: "keefast couldn't download the update: error sending request", update: mockRelease(state.release) });
        break;
      case "closed": {
        // The prototype's Open a Vault story: Family locked, the others recent Vault files.
        const closed = state.vaults.filter((v) => !v.locked);
        state.vaults = state.vaults.filter((v) => v.locked);
        state.recents = [...closed.map((v) => v.location), ...state.recents];
        state.view = { scope: { kind: "allVaults" }, entry: null };
        break;
      }
    }
    changed();
  }

  const backend = {
    kind: "mock" as const,
    commands,
    events,
    simulate,
    dropFiles,
    reset() {
      clearTimeout(clipboardTimer);
      clipboardTimer = undefined;
      state = initialState();
      plugins = createMockPluginStore(changed);
      changed();
    },
  };
  if (typeof window !== "undefined") {
    (window as unknown as { __keefastMock: typeof backend }).__keefastMock = backend;
    const scenes = new URLSearchParams(window.location.search).get("mock");
    for (const scene of scenes?.split(",").filter(Boolean) ?? []) {
      // A scene that only sends an event waits for the UI to listen; the others set the state
      // the UI first reads.
      if (["merge", "saveFailed", "launched", "drop-vault", "drop-keyFile", "drop-plugin"].includes(scene)) setTimeout(() => simulate(scene as MockScene), 1000);
      else simulate(scene as MockScene);
    }
  }
  return backend;
}


