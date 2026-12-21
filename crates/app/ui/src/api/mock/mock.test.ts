import { describe, expect, it } from "vitest";

import { commands as realCommands } from "@/bindings";

import { ApiError, unwrap } from "../index";
import { createContext } from "./context";
import { COMMAND_AREAS, createMockBackend } from "./index";
import { giveShortcuts, type PluginManifest } from "./plugins";
import card from "../../../../../../plugins/card/plugin.json";

describe("mock backend", () => {
  it("answers every command the Tauri app has", () => {
    const mock = createMockBackend();
    expect(Object.keys(mock.commands).sort()).toEqual(Object.keys(realCommands).sort());
  });

  it("has each command in one area alone", () => {
    // `createMockBackend` puts the areas together by spreading them, which keeps the later of
    // two commands with one name without a type error.
    const ctx = createContext();
    const areasOf = new Map<string, string[]>();
    for (const [area, commands] of Object.entries(COMMAND_AREAS)) {
      for (const name of Object.keys(commands(ctx))) areasOf.set(name, [...(areasOf.get(name) ?? []), area]);
    }
    const inMoreThanOne = [...areasOf].filter(([, areas]) => areas.length > 1).map(([name, areas]) => `${name}: ${areas.join(", ")}`);
    expect(inMoreThanOne).toEqual([]);
  });

  it("keeps Recycle Bin Entries out of every Vault's list and one Vault's, but not the Recycle Bin's", async () => {
    const api = unwrap(createMockBackend().commands);
    const personal = (await api.getWorkspace()).vaults.find((vault) => vault.state === "unlocked")!;
    const [github] = await api.listEntries({ scope: { kind: "vault", vault: personal.id }, search: "GitHub", sort: "title", reversed: false });
    await api.deleteEntry(personal.id, github!.id);

    const ids = async (scope: Parameters<typeof api.listEntries>[0]["scope"]) =>
      (await api.listEntries({ scope, search: "", sort: "title", reversed: false })).filter((entry) => entry.vault === personal.id).map((entry) => entry.id);
    expect(await ids({ kind: "allVaults" })).not.toContain(github!.id);
    expect(await ids({ kind: "vault", vault: personal.id })).not.toContain(github!.id);
    const bin = (await api.getWorkspace()).vaults.find((vault) => vault.id === personal.id)!.recycleBin!;
    expect(await ids({ kind: "group", vault: personal.id, group: bin })).toContain(github!.id);
  });

  it("asks before quitting with unsaved changes, and stops asking once they are saved", async () => {
    const api = unwrap(createMockBackend().commands);
    await api.setAutosave(false);
    await api.quit();
    expect((await api.getWorkspace()).pendingQuit).toBeNull();

    const personal = (await api.getWorkspace()).vaults.find((vault) => vault.state === "unlocked")!;
    const [entry] = await api.listEntries({ scope: { kind: "vault", vault: personal.id }, search: "", sort: "title", reversed: false });
    await api.deleteEntry(personal.id, entry!.id);
    await api.quit();
    expect((await api.getWorkspace()).pendingQuit).toEqual({ vaults: [{ vault: personal.id, vaultName: personal.name }], draft: null });

    await api.answerQuit("save");
    // The mock saves in 400 ms.
    await new Promise((saved) => setTimeout(saved, 600));
    expect((await api.getWorkspace()).pendingQuit).toBeNull();
  });

  it("asks about the Entry editor's draft beside unsaved Vaults, and stops once it is given up", async () => {
    const api = unwrap(createMockBackend().commands);
    await api.setAutosave(false);
    await api.setEditorDraft("GitHub");
    await api.quit();
    expect((await api.getWorkspace()).pendingQuit).toEqual({ vaults: [], draft: "GitHub" });
    await api.answerQuit("cancel");
    expect((await api.getWorkspace()).pendingQuit).toBeNull();

    const personal = (await api.getWorkspace()).vaults.find((vault) => vault.state === "unlocked")!;
    const [entry] = await api.listEntries({ scope: { kind: "vault", vault: personal.id }, search: "", sort: "title", reversed: false });
    await api.deleteEntry(personal.id, entry!.id);
    await api.quit();
    expect((await api.getWorkspace()).pendingQuit).toEqual({ vaults: [{ vault: personal.id, vaultName: personal.name }], draft: "GitHub" });
    // Saving the Vaults gives the draft up.
    await api.answerQuit("save");
    await new Promise((saved) => setTimeout(saved, 600));
    expect((await api.getWorkspace()).pendingQuit).toBeNull();

    await api.setEditorDraft(null);
    await api.quit();
    expect((await api.getWorkspace()).pendingQuit).toBeNull();
  });

  it("refuses to restart for an update while the Entry editor holds a draft", async () => {
    const backend = createMockBackend();
    const api = unwrap(backend.commands);
    backend.simulate("update-available");
    await api.setEditorDraft("GitHub");

    await expect(api.installUpdate()).rejects.toThrow("Finish editing “GitHub” before updating: keefast restarts to update.");
    await api.setEditorDraft(null);
    await expect(api.installUpdate()).resolves.toBeNull();
  });

  it("asks before closing a Vault with unsaved changes, then forgets it and offers its Vault file again", async () => {
    const api = unwrap(createMockBackend().commands);
    await api.setAutosave(false);
    const personal = (await api.getWorkspace()).vaults.find((vault) => vault.state === "unlocked")!;
    const [entry] = await api.listEntries({ scope: { kind: "vault", vault: personal.id }, search: "", sort: "title", reversed: false });
    await api.deleteEntry(personal.id, entry!.id);

    await api.closeVault(personal.id);
    expect((await api.getWorkspace()).pendingLock).toMatchObject({ vault: personal.id, closing: true });
    await api.answerLock(personal.id, "discard");

    const after = await api.getWorkspace();
    expect(after.vaults.map((vault) => vault.id)).not.toContain(personal.id);
    expect(after.recentVaults[0]?.path).toBe(personal.location.path);
  });

  it("offers the Key file that last unlocked a Vault file, and forgets it with the setting", async () => {
    const mock = createMockBackend();
    const api = unwrap(mock.commands);
    const locked = (await api.getWorkspace()).vaults.find((vault) => vault.state === "locked")!;
    await api.unlockVault(locked.location, { password: "anything", keyFile: "/media/usb/Work.keyx" });
    await api.lockVault(locked.id);
    expect((await api.getWorkspace()).vaults.find((vault) => vault.id === locked.id)?.location.keyFile).toBe("/media/usb/Work.keyx");

    await api.setRememberKeyFiles(false);

    expect((await api.getWorkspace()).vaults.find((vault) => vault.id === locked.id)?.location.keyFile).toBeNull();
  });

  it("refuses a wrong master password the way the app does", async () => {
    const api = unwrap(createMockBackend().commands);
    const locked = (await api.getWorkspace()).vaults.find((vault) => vault.state === "locked")!;
    const location = { provider: locked.location.provider, path: locked.location.path };
    const failure = await api.unlockVault(location, { password: "wrong", keyFile: null }).catch((e) => e);
    expect(failure).toBeInstanceOf(ApiError);
    expect(failure.kind).toBe("wrongKey");
    await api.unlockVault(location, { password: "anything", keyFile: null });
    expect((await api.getWorkspace()).vaults.find((vault) => vault.id === locked.id)!.state).toBe("unlocked");
  });

  it("searches and keeps secrets out of Entries until revealed", async () => {
    const api = unwrap(createMockBackend().commands);
    const found = await api.listEntries({ scope: { kind: "allVaults" }, search: "git", sort: "title", reversed: false });
    expect(found[0]!.title).toBe("GitHub");
    const github = await api.getEntry(found[0]!.vault, found[0]!.id);
    expect(JSON.stringify(github)).not.toContain("x7#Lq9");
    expect(github.customFields[0]!.value).toBeNull();
    expect(await api.revealPassword(github.vault, github.id)).toBe("x7#Lq9!vR2mZ@pW4");
  });

  it("matches the command palette's commands and finds its Entries", async () => {
    const api = unwrap(createMockBackend().commands);
    const found = await api.searchPalette("git", ["Copy password", "Go to GitHub"]);
    expect(found.names).toEqual([null, { score: 32, positions: [6, 7, 8] }]);
    expect(found.entries[0]!.entry.title).toBe("GitHub");
    expect(found.entries[0]!.found.positions).toEqual([0, 1, 2]);
    expect(found.entries.length).toBeLessThanOrEqual(5);
  });

  it("renames a Vault, and turns its Recycle Bin off so deleting deletes for good", async () => {
    const api = unwrap(createMockBackend().commands);
    const personal = (await api.getWorkspace()).vaults.find((vault) => vault.state === "unlocked")!;
    await api.renameVault(personal.id, "  Home  ");
    expect((await api.getVaultSettings(personal.id)).name).toBe("Home");
    expect((await api.getWorkspace()).vaults.find((vault) => vault.id === personal.id)!.name).toBe("Home");

    const [entry] = await api.listEntries({ scope: { kind: "vault", vault: personal.id }, search: "", sort: "title", reversed: false });
    expect((await api.getEntry(personal.id, entry!.id)).deletesForGood).toBe(false);
    await api.setRecycleBinEnabled(personal.id, false);
    expect((await api.getVaultSettings(personal.id)).recycleBinEnabled).toBe(false);
    expect((await api.getEntry(personal.id, entry!.id)).deletesForGood).toBe(true);
  });

  it("says how strong a password is without revealing it", async () => {
    const api = unwrap(createMockBackend().commands);
    const [github] = await api.listEntries({ scope: { kind: "allVaults" }, search: "github", sort: "title", reversed: false });
    const detail = await api.getEntry(github!.vault, github!.id);
    expect(detail.strength?.score).toBe("strong");
    expect((await api.estimateStrength("aaaa")).score).toBe("weak");
    const generated = await api.generatePassword(null);
    expect(generated.strength.bits).toBeGreaterThan(100);
  });

  it("adds tags from the detail once, keeping the version before", async () => {
    const api = unwrap(createMockBackend().commands);
    const [github] = await api.listEntries({ scope: { kind: "allVaults" }, search: "github", sort: "title", reversed: false });
    const before = await api.getEntry(github!.vault, github!.id);
    await api.addTags(github!.vault, github!.id, "work, dev");
    await api.addTags(github!.vault, github!.id, "work");
    const after = await api.getEntry(github!.vault, github!.id);
    expect(after.tags).toEqual([...before.tags, "work"]);
    expect(after.historyCount).toBe(before.historyCount + 1);
  });

  it("gives a TOTP code with the one after it", async () => {
    const api = unwrap(createMockBackend().commands);
    const [github] = await api.listEntries({ scope: { kind: "allVaults" }, search: "github", sort: "title", reversed: false });
    const code = (await api.getTotpCode(github!.vault, github!.id))!;
    expect(code.next).toMatch(/^\d{6}$/);
  });

  it("refuses an edit of an Entry Merged since the editor read it, until the user keeps it", async () => {
    const mock = createMockBackend();
    const api = unwrap(mock.commands);
    const found = (await api.listEntries({ scope: { kind: "allVaults" }, search: "github", sort: "title", reversed: false }))[0]!;
    await api.setView({ scope: { kind: "allVaults" }, entry: { vault: found.vault, entry: found.id } });
    const opened = await api.getEntry(found.vault, found.id);
    const input = (title: string) => ({
      title, username: opened.username, password: null, url: opened.url, notes: opened.notes, customFields: [],
      tags: opened.tags, color: opened.color, icon: { kind: "standard" as const, number: 0 }, expires: null,
    });

    mock.simulate("merge");
    const merged = await api.getEntry(found.vault, found.id);
    expect(merged.username).not.toBe(opened.username);
    const refused = await api.updateEntry(found.vault, found.id, input("GitHub (edited)"), opened.modified).catch((e) => e);
    expect(refused).toBeInstanceOf(ApiError);
    expect(refused.kind).toBe("entryChanged");
    expect((await api.getEntry(found.vault, found.id)).title).toBe("GitHub");

    await api.updateEntry(found.vault, found.id, input("GitHub (edited)"), merged.modified);
    expect((await api.getEntry(found.vault, found.id)).title).toBe("GitHub (edited)");
    const history = await api.getEntryHistory(found.vault, found.id);
    expect(history.at(-1)!.username).toBe(merged.username);
  });

  it("tells the UI about every change with a higher revision", async () => {
    const mock = createMockBackend();
    const api = unwrap(mock.commands);
    const revisions: number[] = [];
    await mock.events.workspaceChanged.listen((event) => revisions.push(event.payload.revision));
    await api.setTheme("dark");
    await api.lockAll();
    expect(revisions.length).toBeGreaterThanOrEqual(2);
    expect(revisions).toEqual([...revisions].sort((a, b) => a - b));
    expect((await api.getSettings()).theme).toBe("dark");
  });

  it("puts browser requests in the snapshot for the dialogs", async () => {
    const mock = createMockBackend();
    const api = unwrap(mock.commands);
    mock.simulate("pairing");
    const pairing = (await api.getWorkspace()).pendingPairing!;
    await expect(api.approvePairing(pairing.id, "  ")).rejects.toThrow("Give this browser a name.");
    await api.approvePairing(pairing.id, "Firefox at home");
    expect((await api.getWorkspace()).pendingPairing).toBeNull();
    expect((await api.getVaultSettings(pairing.vault)).pairings.map((p) => p.name)).toContain("Firefox at home");
  });

  it("shows browser integration failing until it is turned on again", async () => {
    const mock = createMockBackend();
    const api = unwrap(mock.commands);
    mock.simulate("browserError");
    expect((await api.getSettings()).browser).toMatchObject({ enabled: true, error: true });
    await api.setBrowserIntegration(true);
    expect((await api.getSettings()).browser).toMatchObject({ error: false, browsers: ["Chrome", "Brave"] });
    mock.simulate("configError");
    expect((await api.getSettings()).configError).toContain("Permission denied");
    expect((await api.getWorkspace()).configError).toContain("Permission denied");
  });

  it("keeps Global shortcuts off until set, refusing keys taken or keefast's own, and none where unsupported", async () => {
    const mock = createMockBackend();
    const api = unwrap(mock.commands);
    const status = async () => (await api.getSettings()).globalShortcuts;
    expect((await status()).shortcuts.map((shortcut) => shortcut.state)).toEqual(["off", "off"]);

    await api.setGlobalShortcut("showHide", "Ctrl Alt K");
    expect((await status()).shortcuts[0]).toMatchObject({ keys: "Ctrl Alt K", state: "active" });
    await expect(api.setGlobalShortcut("lockAll", "Ctrl Alt K")).rejects.toThrow("Ctrl Alt K is taken by Show / hide keefast.");
    await expect(api.setGlobalShortcut("lockAll", "Ctrl Alt T")).rejects.toThrow("taken by another app");
    await expect(api.setGlobalShortcut("lockAll", "Ctrl L")).rejects.toThrow("one of keefast's own shortcuts");
    await expect(api.setShortcut("lockAll", "Ctrl Alt K")).rejects.toThrow("taken by the global shortcut Show / hide keefast");
    await api.setGlobalShortcut("showHide", null);
    expect((await status()).shortcuts[0]).toMatchObject({ keys: null, state: "off" });

    mock.simulate("globalShortcuts-unsupported");
    expect((await status()).note).toContain("Wayland");
    await expect(api.setGlobalShortcut("showHide", "Ctrl Alt K")).rejects.toBeInstanceOf(ApiError);
  });

  it("names the Group hiding an Entry from browsers, whatever the Entry's own mark", async () => {
    const mock = createMockBackend();
    const api = unwrap(mock.commands);
    const personal = (await api.getWorkspace()).vaults.find((vault) => vault.state === "unlocked")!;
    const [nubank] = await api.listEntries({ scope: { kind: "vault", vault: personal.id }, search: "Nubank", sort: "title", reversed: false });
    expect(await api.getEntry(personal.id, nubank!.id)).toMatchObject({ hiddenFromBrowser: false, groupHidingFromBrowser: null });

    mock.simulate("browserHiddenGroup");
    expect(await api.getEntry(personal.id, nubank!.id)).toMatchObject({ hiddenFromBrowser: false, groupHidingFromBrowser: "Finance" });
    await api.setHiddenFromBrowser(personal.id, nubank!.id, true);
    expect(await api.getEntry(personal.id, nubank!.id)).toMatchObject({ hiddenFromBrowser: true, groupHidingFromBrowser: "Finance" });
  });

  it("offers to update the Entry a captured login matches, as the backend does", async () => {
    const mock = createMockBackend();
    const api = unwrap(mock.commands);
    mock.simulate("login");
    const login = (await api.getWorkspace()).pendingLogin!;
    expect(login.suggested).toMatchObject({ kind: "update", entry: "w5" });
    expect(login.options[0]!.label).toBe("Update an existing Entry");
    expect(login.options.some((option) => option.target?.kind === "newEntry")).toBe(true);
    await api.saveLogin(login.id, login.suggested, { title: null, username: null });
    expect((await api.getWorkspace()).pendingLogin).toBeNull();
  });

  it("saves a captured login as a new Entry with the title and username the user gave it", async () => {
    const mock = createMockBackend();
    const api = unwrap(mock.commands);
    mock.simulate("login");
    const login = (await api.getWorkspace()).pendingLogin!;
    const target = login.options.find((option) => option.target?.kind === "newEntry")!.target!;

    await api.saveLogin(login.id, target, { title: "My shop", username: "carol@shop.test" });

    const entries = await api.listEntries({ scope: { kind: "allVaults" }, search: "My shop", sort: "title", reversed: false });
    expect(entries).toContainEqual(expect.objectContaining({ title: "My shop", username: "carol@shop.test" }));
  });

  it("asks for the Entries of the site", async () => {
    const mock = createMockBackend();
    const api = unwrap(mock.commands);
    mock.simulate("access");
    const access = (await api.getWorkspace()).pendingAccess!;
    expect(access.entries.map((entry) => entry.title)).toContain("GitHub");
    expect(access.formSite).toBeNull();
  });

  it("remembers a decision for the site and the host its form sends to, both shown", async () => {
    const mock = createMockBackend();
    const api = unwrap(mock.commands);
    mock.simulate("access-form");
    const access = (await api.getWorkspace()).pendingAccess!;
    expect([access.site, access.formSite]).toEqual(["github.com", "auth.github-login.net"]);
    const github = access.entries.find((entry) => entry.title === "GitHub")!;
    await api.answerAccess(access.id, true, true);
    const hosts = (await api.getEntry(github.vault, github.entry)).rememberedAccess.map((access) => access.host);
    expect(hosts).toEqual(expect.arrayContaining(["github.com", "auth.github-login.net"]));
  });

  it("runs the Card Plugin's component for an Entry's Card, protected values left out", async () => {
    const api = unwrap(createMockBackend().commands);
    const [found] = await api.listEntries({ scope: { kind: "allVaults" }, search: "Ultravioleta", sort: "title", reversed: false });
    const entry = await api.getEntry(found!.vault, found!.id);
    expect(entry.facets).toHaveLength(1);
    const card = entry.facets[0]!;
    expect(card).toMatchObject({ plugin: "keefast.card", facet: "card", title: "Card", label: "Mastercard •••• 5676", canCopy: true });
    expect(card.fields.map((field) => [field.key, field.value, field.text])).toEqual([
      ["number", null, "Mastercard •••• 5676"],
      ["holder", "ARTHUR REZENDE", null],
      ["expiry", "08/31", null],
      ["cvv", null, null],
      ["pin", null, null],
    ]);
    expect(JSON.stringify(entry.facets)).not.toMatch(/5162|481|8271/);
    const cvv = card.fields[3]!;
    expect(await api.revealCustomField(entry.vault, entry.id, cvv.name)).toBe("481");

    const github = (await api.listEntries({ scope: { kind: "allVaults" }, search: "github", sort: "title", reversed: false }))[0]!;
    expect((await api.getEntry(github.vault, github.id)).facets).toEqual([]);
  });

  it("lists the facets Plugins contribute, and runs their format and validate hooks", async () => {
    const api = unwrap(createMockBackend().commands);
    const [card] = await api.listFacets();
    expect(card).toMatchObject({ plugin: "keefast.card", facet: "card", detect: ["Card number"], editor: { add: "Add card", remove: "Remove card" } });
    expect(await api.formatOwnedField("keefast.card", "card", "number", "4111111111111111")).toBe("4111 1111 1111 1111");
    expect(await api.formatOwnedField("keefast.card", "card", "expiry", "083")).toBe("08/3");
    expect(await api.formatOwnedField("keefast.card", "card", "expiry", "08/2031")).toBe("08/31");
    expect(await api.validateOwnedField("keefast.card", "card", "number", "4111 1111 1111 1111")).toBeNull();
    expect(await api.validateOwnedField("keefast.card", "card", "number", "4111 1111 1111 1112")).toMatchObject({ severity: "warning" });
    expect(await api.validateOwnedField("keefast.card", "card", "expiry", "01/20")).toMatchObject({ severity: "warning", message: expect.stringContaining("expired") });
    await expect(api.formatOwnedField("keefast.card", "passport", "number", "1")).rejects.toMatchObject({ kind: "notFound" });
  });
  it("shows a Card's label under the title when the Entry has no username, never a protected value", async () => {
    const api = unwrap(createMockBackend().commands);
    const all = await api.listEntries({ scope: { kind: "allVaults" }, search: "", sort: "title", reversed: false });
    const shown = (title: string) => {
      const entry = all.find((candidate) => candidate.title === title)!;
      return [entry.username, entry.label];
    };
    expect(shown("Nubank Ultravioleta")).toEqual(["", "Mastercard •••• 5676"]);
    expect(shown("Company Visa")).toEqual(["", "Visa •••• 1111"]);
    expect(shown("GitHub")).toEqual(["arthur-er", null]);
    expect(JSON.stringify(all)).not.toMatch(/5162 9200|4111 1111|"481"|"737"|"8271"/);

    // A username wins over the Card's label.
    const visa = all.find((entry) => entry.title === "Company Visa")!;
    const detail = await api.getEntry(visa.vault, visa.id);
    await api.createEntry(visa.vault, visa.group, {
      title: "Visa with a login", username: "arthur", password: null, url: "", notes: "", tags: [], color: null,
      icon: { kind: "standard", number: 0 }, expires: null,
      customFields: [{ name: "Card number", value: "4111 1111 1111 1111", protected: true, original: null }],
    });
    const [withLogin] = await api.listEntries({ scope: { kind: "allVaults" }, search: "Visa with a login", sort: "title", reversed: false });
    expect([withLogin!.username, withLogin!.label]).toEqual(["arthur", null]);
    expect(detail.label).toBe("Visa •••• 1111");
  });

  it("gives the Card's copy commands their shortcuts", async () => {
    const api = unwrap(createMockBackend().commands);
    const [found] = await api.listEntries({ scope: { kind: "allVaults" }, search: "Ultravioleta", sort: "title", reversed: false });
    const [facet] = (await api.getEntry(found!.vault, found!.id)).facets;
    expect(facet!.commands).toEqual([
      { id: "copy-number", title: "Copy card number", field: "number", shortcut: "Ctrl Shift C" },
      { id: "copy-cvv", title: "Copy CVV", field: "cvv", shortcut: "Ctrl Shift V" },
      { id: "copy-expiry", title: "Copy expiry", field: "expiry", shortcut: "Ctrl Shift E" },
    ]);
  });

  it("counts down to clearing what was copied, and clears it at once when asked", async () => {
    const mock = createMockBackend();
    const api = unwrap(mock.commands);
    let clearedEvents = 0;
    await mock.events.clipboardCleared.listen(() => {
      clearedEvents += 1;
    });

    const [github] = await api.listEntries({ scope: { kind: "allVaults" }, search: "github", sort: "title", reversed: false });
    const copied = await api.copyField(github!.vault, github!.id, { kind: "password" });
    expect(copied.clearsInSeconds).toBe(30);
    const pending = (await api.getWorkspace()).clipboardClearsIn;
    expect(pending).not.toBeNull();
    expect(pending!).toBeGreaterThan(25);

    await api.clearClipboardNow();
    expect((await api.getWorkspace()).clipboardClearsIn).toBeNull();
    expect(clearedEvents).toBe(1);

    const tokenCopied = await api.copyText("kfa_one_time", true);
    expect(tokenCopied.clearsInSeconds).toBe(30);
    expect((await api.getWorkspace()).clipboardClearsIn).not.toBeNull();
    await api.clearClipboardNow();
    expect((await api.getWorkspace()).clipboardClearsIn).toBeNull();
    expect(clearedEvents).toBe(2);
  });
});

describe("Disabling a Plugin in Settings → Plugins", () => {
  it("drops the Card's subtitle and commands, and frees its shortcuts", async () => {
    const mock = createMockBackend();
    const api = unwrap(mock.commands);
    mock.simulate("plugins-installed");
    const iban = async () => (await api.listPlugins()).plugins.find((plugin) => plugin.id === "acme.iban")!;
    expect((await iban()).refusedShortcuts).toEqual(["Copy IBAN has no shortcut: Ctrl Shift C is taken by the Card Plugin."]);

    await api.setPluginEnabled("keefast.card", false);
    const [visa] = await api.listEntries({ scope: { kind: "allVaults" }, search: "Company Visa", sort: "title", reversed: false });
    expect(visa!.label).toBeNull();
    expect((await api.getEntry(visa!.vault, visa!.id)).facets).toEqual([]);
    expect((await iban()).refusedShortcuts).toEqual([]);

    await api.setPluginEnabled("keefast.card", true);
    const [again] = await api.listEntries({ scope: { kind: "allVaults" }, search: "Company Visa", sort: "title", reversed: false });
    expect(again!.label).toBe("Visa •••• 1111");
  });
});

describe("Plugins' shortcuts, as the host gives them", () => {
  const manifest = card as PluginManifest;
  const withShortcuts = (id: string, name: string, shortcuts: string[]): PluginManifest => ({
    ...manifest,
    id,
    name,
    contributions: {
      facets: manifest.contributions.facets.map((facet) => ({
        ...facet,
        commands: (facet.commands ?? []).slice(0, shortcuts.length).map((command, at) => ({ ...command, shortcut: shortcuts[at] })),
      })),
    },
  });

  it("refuses keefast's own, the keys text fields own, and keys that type", () => {
    const { given, refused } = giveShortcuts([withShortcuts("keefast.card", "Card", ["ctrl+shift+n", "Ctrl V", "Shift E"])], ["Ctrl Shift N"]);
    expect(given.size).toBe(0);
    expect(refused.map((r) => [r.command, r.reason])).toEqual([
      ["copy-number", "Ctrl Shift N is one of keefast's own shortcuts"],
      ["copy-cvv", "Ctrl V is one of keefast's own shortcuts"],
      ["copy-expiry", expect.stringContaining("isn't a shortcut a Plugin can have")],
    ]);
  });

  it("refuses another Plugin's, and keeps the rest of the Plugin", () => {
    const { given, refused } = giveShortcuts([manifest, withShortcuts("example.passport", "Passport", ["Ctrl Shift C", "Ctrl J"])], []);
    expect(given.get("keefast.card/card/copy-number")).toBe("Ctrl Shift C");
    expect(given.get("example.passport/card/copy-cvv")).toBe("Ctrl J");
    expect(refused).toEqual([{ plugin: "example.passport", facet: "card", command: "copy-number", reason: "Ctrl Shift C is taken by the Card Plugin" }]);
  });
});

describe("the Recycle Bin, Duplicate and changing several Entries at once (#205)", () => {
  const setup = async () => {
    const api = unwrap(createMockBackend().commands);
    const personal = (await api.getWorkspace()).vaults.find((vault) => vault.state === "unlocked")!;
    const list = async (scope: Parameters<typeof api.listEntries>[0]["scope"] = { kind: "vault", vault: personal.id }, search = "") =>
      (await api.listEntries({ scope, search, sort: "title", reversed: false })).filter((entry) => entry.vault === personal.id);
    const bin = { kind: "group" as const, vault: personal.id, group: personal.recycleBin! };
    // In the Vault's list or its Recycle Bin's.
    const find = async (title: string) =>
      [...(await list(undefined, title)), ...(await list(bin, title))].find((entry) => entry.title === title)!;
    return { api, personal, list, find, bin };
  };

  it("restores an Entry to the Group it was deleted from, as Undo does", async () => {
    const { api, personal, find } = await setup();
    const github = await find("GitHub");
    await api.deleteEntry(personal.id, github.id);
    expect((await find("GitHub")).inRecycleBin).toBe(true);
    expect(await api.restoreEntry(personal.id, github.id)).toBe(github.group);
    expect(await find("GitHub")).toMatchObject({ group: github.group, inRecycleBin: false });
  });

  it("restores an Entry deleted before keefast to its recorded Group, and refuses one outside the Recycle Bin", async () => {
    const { api, personal, find } = await setup();
    const yahoo = await find("Old Yahoo");
    const email = (await find("Proton Mail")).group;
    expect(await api.restoreEntry(personal.id, yahoo.id)).toBe(email);
    const again = await api.restoreEntry(personal.id, yahoo.id).catch((error) => error);
    expect(again).toBeInstanceOf(ApiError);
  });

  it("empties the Recycle Bin for good in one action", async () => {
    const { api, personal, list, bin } = await setup();
    expect((await list(bin)).length).toBeGreaterThan(0);
    const emptied = await api.emptyRecycleBin(personal.id);
    expect(emptied.entries).toBeGreaterThan(0);
    expect(await list(bin)).toEqual([]);
    expect(await api.emptyRecycleBin(personal.id)).toEqual({ entries: 0, groups: 0 });
  });

  it("duplicates an Entry beside it under a new UUID, without its history", async () => {
    const { api, personal, find, list } = await setup();
    const github = await find("GitHub");
    const copy = await api.duplicateEntry(personal.id, github.id);
    expect(copy).not.toBe(github.id);
    const made = (await list()).find((entry) => entry.id === copy)!;
    expect(made).toMatchObject({ title: "GitHub - Copy", group: github.group, username: github.username });
    expect((await api.getEntry(personal.id, copy)).historyCount).toBe(0);
    const binned = await find("Old Yahoo");
    expect(await api.duplicateEntry(personal.id, binned.id).catch((error) => error)).toBeInstanceOf(ApiError);
  });

  it("moves, tags, colours, deletes and restores several Entries at once, saying which it skipped", async () => {
    const { api, personal, find } = await setup();
    const [a, b] = [await find("GitHub"), await find("Google")];
    const keys = [{ vault: personal.id, entry: a.id }, { vault: personal.id, entry: b.id }];
    const to = (await find("Proton Mail")).group;

    const moved = await api.moveEntries(personal.id, keys, to);
    expect(moved.done.map((key) => key.entry)).toEqual([a.id]);
    expect(moved.skipped.map((key) => key.entry)).toEqual([b.id]);

    await api.editEntries(keys, { kind: "addTags", text: "shared, work" });
    expect((await find("GitHub")).tags).toEqual(expect.arrayContaining(["shared", "work"]));
    await api.editEntries(keys, { kind: "setColor", color: "red" });
    expect((await find("Google")).color).toBe("red");

    expect(await api.entriesDeletedForGood(keys)).toBe(0);
    const deleted = await api.deleteEntries(keys);
    expect(deleted.done).toHaveLength(2);
    expect((await find("GitHub")).inRecycleBin).toBe(true);
    expect(await api.entriesDeletedForGood(keys)).toBe(2);

    const restored = await api.restoreEntries(keys);
    expect(restored.done).toHaveLength(2);
    expect(await find("GitHub")).toMatchObject({ group: to, inRecycleBin: false });
  });

  it("remembers which Groups are collapsed in the sidebar", async () => {
    const { api, find } = await setup();
    const group = (await find("GitHub")).group;
    await api.setGroupCollapsed(group, true);
    expect((await api.getSettings()).collapsedGroups).toEqual([group]);
    await api.setGroupCollapsed(group, false);
    expect((await api.getSettings()).collapsedGroups).toEqual([]);
  });
});

describe("files dropped on the window as a whole", () => {
  const dropped = async (names: string[]) => {
    const mock = createMockBackend();
    const api = unwrap(mock.commands);
    const drops: number[] = [];
    const offered: { keyFile: string | null; pluginPackage: string | null }[] = [];
    await mock.events.filesDropped.listen((event) => drops.push(event.payload.drop));
    await mock.events.filesOffered.listen((event) => offered.push(event.payload));
    (mock as unknown as { dropFiles(names: string[], x: number, y: number): void }).dropFiles(names, 10, 10);
    await api.openDroppedFiles(drops[0]!);
    return { api, drop: drops[0]!, offered };
  };

  it("offers a Vault file to unlock with the Key file dropped with it, as a launch does", async () => {
    const { api, offered } = await dropped(["Work.kdbx", "Work.keyx"]);

    const launch = await api.getLaunch();
    expect(launch.vaultFile).toEqual({ provider: "local", path: "/home/me/Downloads/Work.kdbx" });
    expect(launch.keyFile).toBe("/home/me/Downloads/Work.keyx");
    expect(offered).toEqual([]);
  });

  it("hands a Key file or a Plugin package to the window, and takes the drop", async () => {
    const { api, drop, offered } = await dropped(["Work.keyx", "iban.kfplugin"]);

    expect(offered).toEqual([{ keyFile: "/home/me/Downloads/Work.keyx", pluginPackage: "/home/me/Downloads/iban.kfplugin" }]);
    await expect(api.stageDroppedFiles(drop)).rejects.toThrow("dropped already");
  });
});
