// What the mock's areas share: its state, its events, and the helpers more than one area of
// commands uses (finding a Vault, marking one edited, saving, the workspace snapshot).

import type { EventPayloads, Events } from "@/api/backend";
import type { LoginOption, PendingAgentPairingRequest, UpdateState, WorkspaceSnapshot } from "@/bindings";
import { MockError, notFound } from "./command";
import type { MockEntry, MockVault } from "./data";
import { groupIcon, inBin, locationView, smartListCounts } from "./model";
import { createMockPluginStore } from "./plugin-store";
import { initialState, type MockState } from "./state";

/** Who the mock's browser requests come from: the Pairing's name. */
const MOCK_BROWSER = "Chrome on my laptop";

/** When the mock started, in seconds since 1970. */
const MOCK_START = Date.now() / 1000;

/** The mock's shared state and helpers; `reset` starts it over. */
export function createContext() {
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
      if (!state.vaults.some((other) => !other.locked && (other.unsaved || other.saving)) && askedDraft() === null) state.quitAsked = false;
      changed();
    }, 400);
  }

  /** The Entry editor's draft, while quitting asks about it: until the user gives it up. */
  function askedDraft(): string | null {
    return state.draftGivenUp ? null : state.editorDraft;
  }

  function readable(): MockVault[] {
    return state.vaults.filter((v) => !v.locked && state.pendingLock?.vault !== v.id);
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
        const draft = askedDraft();
        return state.quitAsked && (unsaved.length > 0 || draft !== null) ? { vaults: unsaved.map((v) => ({ vault: v.id, vaultName: v.name })), draft } : null;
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

  /** Closes a Vault: forgotten until opened again, its Vault file first among the recent ones. */
  function close(v: MockVault) {
    state.vaults = state.vaults.filter((other) => other.id !== v.id);
    state.recents = [v.location, ...state.recents.filter((r) => r.path !== v.location.path)];
    const scope = state.view.scope;
    if ((scope.kind === "vault" || scope.kind === "group") && scope.vault === v.id) {
      state.view = { scope: { kind: "allVaults" }, entry: null };
    }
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

  /** The pairing request to show: the oldest this desktop made, else the oldest. */
  function frontPairingRequest(): PendingAgentPairingRequest | null {
    const front = state.agentPairingRequests.find((r) => r.startedHere) ?? state.agentPairingRequests[0];
    if (!front) return null;
    const { code: _code, wrongCodes: _wrongCodes, ...shown } = front;
    return { ...shown, more: state.agentPairingRequests.length - 1 };
  }

  function setUpdates(status: UpdateState["status"]) {
    state.updates = { ...state.updates, status };
    emit("updateState", structuredClone(state.updates));
  }

  function reset() {
    clearTimeout(clipboardTimer);
    clipboardTimer = undefined;
    state = initialState();
    plugins = createMockPluginStore(changed);
    changed();
  }

  return {
    // Read through the context, never kept: `reset` replaces the state and the Plugins.
    get state() {
      return state;
    },
    get plugins() {
      return plugins;
    },
    get clipboardTimer() {
      return clipboardTimer;
    },
    set clipboardTimer(timer: ReturnType<typeof setTimeout> | undefined) {
      clipboardTimer = timer;
    },
    get recentPasswords() {
      return recentPasswords;
    },
    set recentPasswords(passwords: { password: string; at: number }[]) {
      recentPasswords = passwords;
    },
    events,
    reset,
    dropFiles,
    emit,
    changed,
    vault,
    entryOf,
    edited,
    save,
    readable,
    snapshot,
    close,
    takeDrop,
    scheduleCopy,
    setUpdates,
  };
}

export type MockContext = ReturnType<typeof createContext>;
