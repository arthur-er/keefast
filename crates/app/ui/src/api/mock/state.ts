// The mock backend's state: what the real backend keeps in its workspace and app config, as the
// mock starts with it.

import type {
  AgentHostView,
  AiTool,
  AppSettings,
  EncryptionSettings,
  GeneratorOptions,
  GlobalShortcutName,
  GlobalShortcutSupport,
  LaunchInfo,
  Location,
  PendingAgentConsent,
  PendingAgentPairingRequest,
  PendingAgentPrompt,
  UpdateState,
  View,
} from "@/bindings";
import { fakeRecents, fakeVaults, type MockVault } from "./data";

const DEFAULT_GENERATOR: GeneratorOptions = {
  mode: "characters",
  characters: { length: 20, lowercase: true, uppercase: true, digits: true, symbols: true, excludeLookalikes: false, exclude: "" },
  passphrase: { words: 6, separator: "-", capitalize: false, digit: false },
};

export interface MockState {
  vaults: MockVault[];
  recents: Location[];
  view: View;
  revision: number;
  settings: Omit<AppSettings, "browser" | "configError" | "trayAvailable" | "globalShortcuts"> & { browserIntegration: boolean };
  pendingLock: { vault: number; canCancel: boolean; closing: boolean } | null;
  /** The copies of Vaults the mock "wrote", newest last: nothing is written to disk. */
  copies: { vault: number; path: string; format: "kdbx" | "csv" | "emergencySheet"; group: string | null }[];
  /** The Key file that last unlocked each Vault file, by its path, while remembering is on. */
  keyFiles: Map<string, string>;
  /** Whether the user asked to quit and keefast waits on unsaved changes. A browser tab can't
   * quit, so once nothing is unsaved the mock just stops waiting. */
  quitAsked: boolean;
  /** The Entry editor's draft, by its Entry's title (empty for a new Entry), while it holds
   * changes not yet in a Vault. Quitting asks about it until the user answers. */
  editorDraft: string | null;
  /** Whether the user answered quitting knowing the draft is lost. */
  draftGivenUp: boolean;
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
  /** Whether the export the import dialog picks has rows that can't be read (`import-broken`). */
  importBroken: boolean;
  /** Whether the desktop "has a Tray": without one, closing to the Tray minimizes. */
  trayAvailable: boolean;
  /** How the desktop "lets keefast have" Global shortcuts: registered by keefast, by the Wayland
   * portal (which decides the keys), or not at all. */
  globalShortcutSupport: GlobalShortcutSupport;
  /** The keys of each Global shortcut that is on. */
  globalShortcuts: Partial<Record<GlobalShortcutName, string>>;
  /** Why the OS "refused" a Global shortcut's keys at startup. */
  globalShortcutErrors: Partial<Record<GlobalShortcutName, string>>;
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

export function initialState(): MockState {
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
    copies: [],
    keyFiles: new Map(),
    quitAsked: false,
    editorDraft: null,
    draftGivenUp: false,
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
    importBroken: false,
    trayAvailable: true,
    globalShortcutSupport: "native",
    globalShortcuts: {},
    globalShortcutErrors: {},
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
