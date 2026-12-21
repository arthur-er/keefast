// The mock's app settings commands, and quitting.

import type { Commands } from "@/api/backend";
import type { AppSettings, GlobalShortcutName, GlobalShortcutsStatus } from "@/bindings";
import { DEFAULT_SHORTCUTS, FIXED_SHORTCUTS, holderOf, parseCombo, type ShortcutName, SHORTCUTS } from "@/lib/shortcuts";
import { command, MockError } from "../command";
import type { MockContext } from "../context";
import { shortcutsOf } from "../plugins";
import type { MockState } from "../state";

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

const GLOBAL_SHORTCUTS: readonly GlobalShortcutName[] = ["showHide", "lockAll"];
const SUGGESTED: Record<GlobalShortcutName, string> = { showHide: "Ctrl Alt K", lockAll: "Ctrl Alt Shift L" };
const GLOBAL_TITLES: Record<GlobalShortcutName, string> = { showHide: "Show / hide keefast", lockAll: "Lock all Vaults" };
export const GLOBAL_UNSUPPORTED =
  "Your desktop doesn't let apps have global shortcuts (Wayland without the desktop portal's GlobalShortcuts). To show keefast from anywhere, bind keys to run keefast in your desktop's keyboard settings: the running keefast comes to the front.";
/** Keys another app "has": GNOME and Ubuntu open a terminal with them. */
export const TAKEN_BY_ANOTHER_APP = "Ctrl Alt T";
const TEXT_KEYS = ["Ctrl C", "Ctrl V", "Ctrl X", "Ctrl Z", "Ctrl Y", "Ctrl A", "Ctrl Shift Z"];

/** The Global shortcuts as `get_settings` says them. The portal "gives" the keys suggested at once. */
function globalShortcutsStatus(ctx: MockContext): GlobalShortcutsStatus {
  const support = ctx.state.globalShortcutSupport;
  return {
    support,
    note: support === "unsupported" ? GLOBAL_UNSUPPORTED : null,
    shortcuts: GLOBAL_SHORTCUTS.map((name) => {
      const keys = ctx.state.globalShortcuts[name] ?? null;
      const error = keys === null ? null : (ctx.state.globalShortcutErrors[name] ?? (support === "unsupported" ? GLOBAL_UNSUPPORTED : null));
      return {
        name,
        keys,
        suggested: SUGGESTED[name],
        state: keys === null ? "off" : error ? "failed" : "active",
        error,
        trigger: keys !== null && !error && support === "portal" ? keys.replaceAll(" ", "+") : null,
      };
    }),
  };
}

/** The checks of the backend's `global_shortcuts::check`, briefly, and the OS refusing keys
 * another app has. */
function checkGlobal(ctx: MockContext, name: GlobalShortcutName, keys: string) {
  if (ctx.state.globalShortcutSupport === "unsupported") throw new MockError("invalid", GLOBAL_UNSUPPORTED);
  const combo = parseCombo(keys);
  if (!combo.key || ["escape", ",", "tab"].includes(combo.key)) throw new MockError("invalid", `${keys} can't be a global shortcut.`);
  if (!combo.ctrl && !combo.alt && !combo.meta) throw new MockError("invalid", `${keys} would stop that key working in every other app: add Ctrl, Alt or Super.`);
  if (holderOf(keys, TEXT_KEYS.map((taken) => ({ keys: [taken] })))) throw new MockError("invalid", `${keys} is taken by text fields in every app (copy, paste, undo…).`);
  if (holderOf(keys, Object.values(SHORTCUTS).map((taken) => ({ keys: taken })))) throw new MockError("invalid", `${keys} is one of keefast's own shortcuts, in its window.`);
  const other = GLOBAL_SHORTCUTS.find((global) => global !== name && holderOf(keys, [{ keys: [ctx.state.globalShortcuts[global] ?? ""] }]));
  if (other) throw new MockError("invalid", `${keys} is taken by ${GLOBAL_TITLES[other]}.`);
  if (holderOf(keys, [{ keys: [TAKEN_BY_ANOTHER_APP] }])) throw new MockError("invalid", `${keys} is taken by another app or by your desktop.`);
}

/** The app settings commands, over the mock's shared state. */
export function settingsCommands(ctx: MockContext) {
  const { changed, save } = ctx;

  return {
    getSettings: command((): AppSettings => {
      const { browserIntegration, ...settings } = ctx.state.settings;
      return {
        ...structuredClone(settings),
        browser: browserIntegration ? BROWSER_STATUS[ctx.state.browserHosts] : { enabled: false, message: null, error: false, browsers: [] },
        trayAvailable: ctx.state.trayAvailable,
        globalShortcuts: globalShortcutsStatus(ctx),
        configError: ctx.state.configError,
      };
    }),
    setTheme: command((theme) => {
      ctx.state.settings.theme = theme;
      changed();
      return null;
    }),
    setIdleLockAfter: command((seconds) => {
      ctx.state.settings.idleLockSeconds = seconds || null;
      changed();
      return null;
    }),
    setLockOnOsLock: command((enabled) => {
      ctx.state.settings.lockOnOsLock = enabled;
      changed();
      return null;
    }),
    setClipboardClearAfter: command((seconds) => {
      ctx.state.settings.clipboardClearSeconds = seconds || null;
      changed();
      return null;
    }),
    setAutosave: command((enabled) => {
      ctx.state.settings.autosave = enabled;
      changed();
      return null;
    }),
    setBrowserIntegration: command((enabled) => {
      ctx.state.settings.browserIntegration = enabled;
      // Turned on again, the native host registers anew: as the real one, it works this time.
      if (enabled) ctx.state.browserHosts = "ok";
      changed();
      return null;
    }),
    setRememberKeyFiles: command((enabled) => {
      ctx.state.settings.rememberKeyFiles = enabled;
      if (!enabled) ctx.state.keyFiles.clear();
      changed();
      return null;
    }),
    setCloseToTray: command((enabled) => {
      ctx.state.settings.closeToTray = enabled;
      changed();
      return null;
    }),
    // A browser tab can't quit: the mock asks about unsaved changes, as the app does, and
    // otherwise only answers.
    quit: command(() => {
      const unsaved = ctx.state.vaults.filter((v) => !v.locked && v.unsaved);
      if (unsaved.length === 0 && ctx.state.editorDraft === null) return null;
      if (!ctx.state.quitAsked) ctx.state.draftGivenUp = false;
      ctx.state.quitAsked = true;
      if (ctx.state.settings.autosave) unsaved.forEach(save);
      changed();
      return null;
    }),
    answerQuit: command((answer) => {
      if (!ctx.state.quitAsked) return null;
      if (answer === "save") {
        ctx.state.draftGivenUp = true;
        const unsaved = ctx.state.vaults.filter((v) => !v.locked && v.unsaved);
        unsaved.forEach(save);
        // Nothing left to save: keefast would quit here.
        if (unsaved.length === 0 && !ctx.state.vaults.some((v) => v.saving)) ctx.state.quitAsked = false;
      } else {
        ctx.state.quitAsked = false;
      }
      changed();
      return null;
    }),
    // Only quitting reads the draft, so nothing is told unless it waits for an answer.
    setEditorDraft: command((draft) => {
      ctx.state.editorDraft = draft;
      if (ctx.state.quitAsked) changed();
      return null;
    }),
    getStartOnBoot: command(() => ctx.state.startOnBoot),
    setStartOnBoot: command((enabled) => {
      ctx.state.startOnBoot = enabled;
      return null;
    }),
    setDownloadFavicons: command((enabled) => {
      ctx.state.settings.downloadFavicons = enabled;
      changed();
      return null;
    }),
    // The checks of the backend's `shortcuts::check`, briefly.
    setShortcut: command((name: string, keys: string | null) => {
      const changedKeys = { ...ctx.state.settings.shortcuts };
      if (keys === null) delete changedKeys[name];
      else {
        if (!(name in DEFAULT_SHORTCUTS) || FIXED_SHORTCUTS.includes(name as ShortcutName)) throw new MockError("invalid", "This shortcut can't be changed.");
        const others = Object.entries(SHORTCUTS).filter(([other]) => other !== name).map(([, taken]) => ({ keys: taken }));
        if (holderOf(keys, others)) throw new MockError("invalid", `${keys} is taken by another of keefast's shortcuts.`);
        const global = GLOBAL_SHORTCUTS.find((name) => holderOf(keys, [{ keys: [ctx.state.globalShortcuts[name] ?? ""] }]));
        if (global) throw new MockError("invalid", `${keys} is taken by the global shortcut ${GLOBAL_TITLES[global]}.`);
        const held = [...shortcutsOf(ctx.plugins.runs).given.values()].map((taken) => ({ keys: [taken] }));
        if (holderOf(keys, held)) throw new MockError("invalid", `${keys} is taken by the Card Plugin.`);
        changedKeys[name] = [keys];
      }
      ctx.state.settings.shortcuts = changedKeys;
      changed();
      return null;
    }),
    setGlobalShortcut: command((name: GlobalShortcutName, keys: string | null) => {
      if (keys !== null) checkGlobal(ctx, name, keys.trim());
      const next = { ...ctx.state.globalShortcuts };
      if (keys === null) delete next[name];
      else next[name] = keys.trim();
      ctx.state.globalShortcuts = next;
      delete ctx.state.globalShortcutErrors[name];
      changed();
      return null;
    }),
    setGroupCollapsed: command((groupId, collapsed) => {
      const groups = new Set(ctx.state.settings.collapsedGroups);
      if (collapsed) groups.add(groupId);
      else groups.delete(groupId);
      ctx.state.settings.collapsedGroups = [...groups];
      return null;
    }),
    setEntryListOrder: command((order) => {
      ctx.state.settings.entryList = order;
      return null;
    }),
    setPaneWidths: command((widths) => {
      ctx.state.settings.paneWidths = widths;
      return null;
    }),
  } satisfies Partial<Commands>;
}
