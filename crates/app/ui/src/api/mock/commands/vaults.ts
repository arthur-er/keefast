// The mock's Vault commands: unlocking, creating, locking, closing, saving and syncing Vaults,
// Merging another Vault file into one, importing credentials into one, and Vault settings.

import type { Commands } from "@/api/backend";
import type { EncryptionSettings, ImportFormat, ImportPreview, Location, MasterKeyParts } from "@/bindings";
import { command, MockError } from "../command";
import type { MockContext } from "../context";
import { fakeVaults, type MockEntry } from "../data";
import { group, locationView, now } from "../model";

/** What a master key typed is made of: the Key file alone when the password is empty. */
const keyParts = (key: { password: string; keyFile: string | null }): MasterKeyParts =>
  key.keyFile === null ? "password" : key.password ? "passwordAndKeyFile" : "keyFile";

const DEFAULT_ENCRYPTION: EncryptionSettings = {
  cipher: "aes256",
  kdf: { kind: "argon2id", memoryKib: 65536, iterations: 5, parallelism: 4 },
};

/** What the mock's exported files hold: the same credentials whatever the file, in Groups for the
 * formats that have folders. */
const IMPORTED = [
  { title: "GitHub", username: "octocat", url: "https://github.com", folder: [] },
  { title: "Gmail", username: "jane@example.com", url: "https://mail.google.com", folder: ["Email"] },
  { title: "Work mail", username: "jane@work.example", url: "https://mail.work.example", folder: ["Work", "Email"] },
  { title: "Router", username: "admin", url: "http://192.168.1.1", folder: [] },
  { title: "Netflix", username: "jane@example.com", url: "https://www.netflix.com", folder: ["Streaming"] },
] as const;

/** The file the mock's dialog picks for each format. */
const EXPORT_FILES: Record<ImportFormat, string> = {
  browserCsv: "~/Downloads/Chrome Passwords.csv",
  bitwardenJson: "~/Downloads/bitwarden_export.json",
  bitwardenCsv: "~/Downloads/bitwarden_export.csv",
  onePasswordCsv: "~/Downloads/1Password.csv",
  onePux: "~/Downloads/1PasswordExport.1pux",
  keepassXml: "~/Downloads/Passwords.xml",
};

/** What the mock's file at `path`, read as `format`, holds. The file's name decides: "notes" isn't
 * an export, "broken" has rows that can't be read, "empty" holds nothing. */
function mockExport(path: string, format: ImportFormat) {
  if (!path.trim()) throw new MockError("invalid", "Choose a file to import.");
  if (path.includes("notes")) throw new MockError("invalid", "This file isn't an export in the format you chose.");
  const folders = !["browserCsv", "onePasswordCsv"].includes(format);
  const entries = path.includes("empty") ? [] : IMPORTED.map((entry) => ({ ...entry, folder: folders ? [...entry.folder] : [] }));
  return { entries, skipped: path.includes("broken") ? 2 : 0 };
}

/** The Vault commands, over the mock's shared state. */
export function vaultCommands(ctx: MockContext) {
  const { emit, changed, vault, edited, save, close } = ctx;

  function lockVaults(ids: number[], canCancel: boolean, closing = false) {
    for (const id of ids) {
      const v = vault(id);
      if (v.unsaved && !v.locked) {
        if (ctx.state.settings.autosave) save(v);
        ctx.state.pendingLock ??= { vault: v.id, canCancel, closing };
      } else if (closing) {
        close(v);
      } else {
        v.locked = true;
      }
    }
    ctx.recentPasswords = [];
    clearTimeout(ctx.clipboardTimer);
    ctx.clipboardTimer = undefined;
    if (ctx.state.clipboardClearsAt !== null) {
      ctx.state.clipboardClearsAt = null;
      emit("clipboardCleared", {});
    }
    changed();
  }

  return {
    defaultEncryption: command(() => structuredClone(DEFAULT_ENCRYPTION)),
    // The prototype's rates: no key derivation runs in the browser.
    estimateUnlockTime: command(({ kdf }: EncryptionSettings) =>
      kdf.kind === "aesKdf" ? kdf.rounds / 2.4e6 : (kdf.memoryKib / 1024) * kdf.iterations / Math.max(kdf.parallelism, 1) / 420,
    ),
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
        throw new MockError("notFound", "The Key file could not be found.");
      }
      // The Key file that unlocked it is offered next time; none forgets one remembered.
      if (ctx.state.settings.rememberKeyFiles) {
        if (key.keyFile) ctx.state.keyFiles.set(location.path, key.keyFile);
        else ctx.state.keyFiles.delete(location.path);
      }
      const existing = ctx.state.vaults.find((v) => v.location.path === location.path);
      if (existing) {
        existing.locked = false;
        ctx.state.view = { scope: { kind: "vault", vault: existing.id }, entry: null };
        changed();
        return existing.id;
      }
      // A fake Vault closed by the "closed" scene opens with its Entries again.
      const reopened = fakeVaults().find((v) => v.location.path === location.path);
      if (reopened && !ctx.state.vaults.some((v) => v.id === reopened.id)) {
        ctx.state.vaults.push({ ...reopened, locked: false });
        ctx.state.vaults.sort((x, y) => x.id - y.id);
        ctx.state.recents = ctx.state.recents.filter((r) => r.path !== location.path);
        ctx.state.view = { scope: { kind: "vault", vault: reopened.id }, entry: null };
        changed();
        return reopened.id;
      }
      if (location.path.includes("Old-2019")) {
        // The prototype's missing Vault file.
        throw new MockError("notFound", "The Vault file could not be found.");
      }
      const id = Math.max(-1, ...ctx.state.vaults.map((v) => v.id)) + 1;
      const name = locationView(location).name;
      ctx.state.vaults.push({
        id, name, location, locked: false,
        groups: [{ id: "root", name, parent: null }, { id: "bin", name: "Recycle Bin", parent: "root" }],
        entries: [], recycleBin: "bin", recycleBinEnabled: true, browserGroup: null, unsaved: false, saving: false, saveFailed: false,
        sync: location.provider === "dropbox" ? "synced" : null, masterKey: "password", pairings: [], policy: "ask", customIcons: [],
      });
      ctx.state.recents = ctx.state.recents.filter((r) => r.path !== location.path);
      ctx.state.view = { scope: { kind: "vault", vault: id }, entry: null };
      changed();
      return id;
    }),
    createVault: command(async (input) => {
      if (!input.path.trim()) throw new MockError("invalid", "Choose where to save the Vault file.");
      if (!input.key.password && !input.key.keyFile) throw new MockError("invalid", "Set a master password, a Key file, or both.");
      if (ctx.state.vaults.some((v) => !v.locked && v.location.path === input.path)) {
        throw new MockError("alreadyOpen", "A Vault from this Vault file is open. Choose another file, or lock and reopen that Vault.");
      }
      // The Vault files the mock knows exist, locked or recent.
      const location: Location = { provider: input.provider, path: input.provider === "dropbox" ? `/${input.path.replace(/^\/+/, "")}` : input.path };
      if ([...ctx.state.vaults.map((v) => v.location), ...ctx.state.recents].some((l) => l.provider === location.provider && l.path === location.path)) {
        throw new MockError("conflict", "A file is already there. keefast never replaces a file with a new Vault.");
      }
      await new Promise((resolve) => setTimeout(resolve, 600));
      const id = Math.max(-1, ...ctx.state.vaults.map((v) => v.id)) + 1;
      const name = input.name.trim() || locationView(location).name;
      ctx.state.vaults.push({
        id, name, location, locked: false,
        groups: [{ id: "root", name, parent: null }], entries: [], recycleBin: null, recycleBinEnabled: true, browserGroup: null,
        unsaved: false, saving: false, saveFailed: false, sync: location.provider === "dropbox" ? "synced" : null, masterKey: keyParts(input.key), pairings: [], policy: "ask", customIcons: [],
      });
      ctx.state.view = { scope: { kind: "vault", vault: id }, entry: null };
      changed();
      return id;
    }),
    forgetRecent: command((location: Location) => {
      ctx.state.recents = ctx.state.recents.filter((r) => r.path !== location.path);
      ctx.state.keyFiles.delete(location.path);
      changed();
      return null;
    }),
    lockAll: command(() => {
      lockVaults(ctx.state.vaults.filter((v) => !v.locked).map((v) => v.id), true);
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
      if (ctx.state.pendingLock?.vault !== id) return null;
      if (answer === "cancel") {
        if (ctx.state.pendingLock.canCancel) ctx.state.pendingLock = null;
      } else if (answer === "discard") {
        const closing = ctx.state.pendingLock.closing;
        ctx.state.pendingLock = null;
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
      for (const v of ctx.state.vaults) if (!v.locked && (v.unsaved || v.saveFailed)) save(v);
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
      for (const v of ctx.state.vaults) {
        if (v.locked || !v.sync || v.saving) continue;
        // Out of reach until Dropbox lets keefast in again.
        if (v.trouble?.reconnect && ctx.state.dropboxAccount) {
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
    chooseVaultFileToMerge: command(() => "~/Backups/Personal (old laptop).kdbx"),
    // The file's name decides how it goes: "notes" isn't a Vault file, "other-key" has another
    // Master key ("wrong" is never it), and "same" holds nothing the Vault lacks.
    mergeVaultFile: command(async (id, path, key) => {
      const v = vault(id);
      if (!path.trim()) throw new MockError("invalid", "Choose a Vault file to Merge.");
      if (path === v.location.path) {
        throw new MockError("invalid", "This is the Vault's own Vault file. Choose another Vault file to Merge into it.");
      }
      if (!path.endsWith(".kdbx") || path.includes("notes")) {
        throw new MockError("invalid", "This file isn't a Vault file keefast can read, so there is nothing to Merge.");
      }
      // Key derivation takes a moment.
      await new Promise((resolve) => setTimeout(resolve, 900));
      const otherKey = path.includes("other-key");
      if (key?.password === "wrong" || (otherKey && !key) || (!otherKey && key && !key.password && !key.keyFile)) {
        throw new MockError("wrongKey", "Wrong master password or Key file.");
      }
      if (path.includes("same")) return { changes: [] };
      const root = v.groups.find((g) => g.parent === null)!.id;
      const made = (title: string, username: string, url: string): MockEntry => ({
        id: `n${ctx.state.nextId++}`, title, brand: "", username, password: "merged-in", url, notes: "", tags: [],
        color: null, icon: { kind: "standard", number: 0 }, totp: null, attachments: [], fields: [], expires: null,
        created: now(), modified: now(), group: root, previousGroup: null, history: [], access: [],
      });
      v.entries.push(made("Old router", "admin", "http://192.168.1.1"), made("Library card", "reader", "https://library.example"));
      edited(v);
      return { changes: ["2 Entries added", "1 Entry updated"] };
    }),
    // A file of the format asked for, with rows that can't be read after `import-broken`.
    chooseFileToImport: command((format) => {
      const file = EXPORT_FILES[format];
      return ctx.state.importBroken ? file.replace(/(\.[^.]+)$/, " (broken)$1") : file;
    }),
    previewImport: command(async (path, format): Promise<ImportPreview> => {
      const { entries, skipped } = mockExport(path, format);
      // Reading a large export takes a moment.
      await new Promise((resolve) => setTimeout(resolve, 300));
      const groups: string[] = [];
      for (const { folder } of entries) {
        for (let depth = 1; depth <= folder.length; depth++) {
          const path = folder.slice(0, depth).join(" / ");
          if (!groups.includes(path)) groups.push(path);
        }
      }
      return { entries: entries.length, skipped, titles: entries.map((e) => e.title), groups, moreGroups: 0 };
    }),
    importCredentials: command(async (id, path, format, into) => {
      const v = vault(id);
      const { entries, skipped } = mockExport(path, format);
      const top = group(v, into.kind === "group" ? into.group : into.parent).id;
      if (into.kind === "newGroup" && !into.name.trim()) throw new MockError("invalid", "Name the new Group.");
      await new Promise((resolve) => setTimeout(resolve, 300));
      // The Groups made in Groups the Vault had, as the backend returns them to undo with.
      const made: string[] = [];
      const fresh = new Set<string>();
      const makeGroup = (name: string, parent: string) => {
        const id = `g${ctx.state.nextId++}`;
        v.groups.push({ id, name, parent });
        if (!fresh.has(parent)) made.push(id);
        fresh.add(id);
        return id;
      };
      const root = into.kind === "newGroup" ? makeGroup(into.name.trim(), top) : top;
      const added: string[] = [];
      for (const entry of entries) {
        let at = root;
        for (const name of entry.folder) {
          at = v.groups.find((g) => g.parent === at && g.name === name && g.id !== v.recycleBin)?.id ?? makeGroup(name, at);
        }
        const id = `n${ctx.state.nextId++}`;
        v.entries.push({
          id, title: entry.title, brand: "", username: entry.username, password: "imported", url: entry.url, notes: "", tags: [],
          color: null, icon: { kind: "standard", number: 0 }, totp: null, attachments: [], fields: [], expires: null,
          created: now(), modified: now(), group: at, previousGroup: null, history: [], access: [],
        } satisfies MockEntry);
        added.push(id);
      }
      edited(v);
      return { entries: added, groups: made, skipped };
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
        encryption: structuredClone(ctx.state.encryption.get(v.id) ?? DEFAULT_ENCRYPTION),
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
      ctx.state.encryption.set(v.id, structuredClone(input.encryption));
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
  } satisfies Partial<Commands>;
}
