import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

import { api } from "@/api";
import { createQueryClient } from "@/api/queries";
import type { VaultSummary } from "@/bindings";
import { TooltipProvider } from "@/kit";

import { ImportCredentialsCard } from "./ImportCredentials";

// Over the mock backend, whose exports hold the same five credentials (GitHub, Gmail, Work mail,
// Router, Netflix), in Groups for the formats that have folders: the file is picked in Rust's
// dialog and read there, the card shows what it would add, and imports it into a new Group or a
// Group the user picks.

const SLOW = { timeout: 3000 };

beforeAll(() => {
  // The Switch measures itself, which jsdom can't.
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
  // The format menu scrolls to its choice, which jsdom can't.
  Element.prototype.scrollIntoView ??= () => {};
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

async function personal(): Promise<VaultSummary> {
  return (await api.getWorkspace()).vaults.find((v) => v.state === "unlocked" && v.location.path.endsWith("Personal.kdbx"))!;
}

function renderCard(vault: VaultSummary, onClose = () => {}) {
  render(
    <QueryClientProvider client={createQueryClient()}>
      <TooltipProvider>
        <ImportCredentialsCard vault={vault.id} name={vault.name} onClose={onClose} />
      </TooltipProvider>
    </QueryClientProvider>,
  );
}

const pick = (path: string) => vi.spyOn(api, "chooseFileToImport").mockResolvedValue(path);
// Not the Group picker's "Import into: …".
const importButton = () => screen.getByRole("button", { name: /^Import(?! into)/ });

/** Picks `path` in the dialog, and returns the dialog, to see what it was asked for. */
async function choose(path: string) {
  const dialog = pick(path);
  fireEvent.click(screen.getByRole("button", { name: "Choose…" }));
  await screen.findByText(path);
  return dialog;
}

describe("Importing credentials", () => {
  it("shows what the file will add before anything is written, never a password", async () => {
    const vault = await personal();
    const imported = vi.spyOn(api, "importCredentials");
    renderCard(vault);
    expect(importButton()).toHaveProperty("disabled", true);

    await choose("~/Downloads/Chrome Passwords.csv");

    const preview = await screen.findByRole("status", { name: "What the import will add" }, SLOW);
    await within(preview).findByText("5 Entries will be added", undefined, SLOW);
    expect(preview.textContent).toContain("GitHub, Gmail, Work mail, Router, Netflix");
    expect(preview.textContent).not.toContain("imported");
    expect(importButton().textContent).toContain("Import 5 Entries");
    expect(importButton()).toHaveProperty("disabled", false);
    expect(imported).not.toHaveBeenCalled();
    expect((await personal()).unsavedChanges).toBe(false);
  });

  it("reads the file as the format chosen, and lists the Groups its folders make", async () => {
    const vault = await personal();
    const previewed = vi.spyOn(api, "previewImport");
    renderCard(vault);
    const dialog = await choose("~/Downloads/bitwarden_export.json");
    await screen.findByText("5 Entries will be added", undefined, SLOW);
    expect(dialog).toHaveBeenCalledWith("browserCsv");
    expect(previewed).toHaveBeenLastCalledWith("~/Downloads/bitwarden_export.json", "browserCsv");

    fireEvent.click(screen.getByRole("combobox", { name: "Exported from" }));
    fireEvent.keyDown(await screen.findByRole("option", { name: "Bitwarden (JSON)" }), { key: "Enter" });

    await waitFor(() => expect(previewed).toHaveBeenLastCalledWith("~/Downloads/bitwarden_export.json", "bitwardenJson"));
    const preview = await screen.findByRole("status", { name: "What the import will add" });
    await waitFor(() => expect(preview.textContent).toContain("In Groups “Email”, “Work”, “Work / Email”, “Streaming”"), SLOW);
    expect(screen.getByRole("textbox", { name: "New Group's name" })).toHaveProperty("value", "Imported from Bitwarden");
  });

  it("counts and reports the rows it can't read", async () => {
    const vault = await personal();
    renderCard(vault);

    await choose("~/Downloads/broken.csv");

    expect(await screen.findByText("2 rows can't be read and will be skipped.", undefined, SLOW)).toBeTruthy();
  });

  it("says why a file isn't the export chosen, and can't import it", async () => {
    const vault = await personal();
    renderCard(vault);

    await choose("~/Documents/notes.txt");

    expect((await screen.findByRole("alert", undefined, SLOW)).textContent).toContain("This file isn't an export in the format you chose.");
    expect(importButton()).toHaveProperty("disabled", true);
  });

  it("imports into a new Group as an unsaved change, then undoes it", async () => {
    const vault = await personal();
    const imported = vi.spyOn(api, "importCredentials");
    renderCard(vault);
    await choose("~/Downloads/Chrome Passwords.csv");
    await screen.findByText("5 Entries will be added", undefined, SLOW);
    const top = (await api.listGroups(vault.id)).id;

    fireEvent.click(importButton());

    expect(await screen.findByText(`Imported 5 Entries into “Imported from browser”`, undefined, SLOW)).toBeTruthy();
    expect(imported).toHaveBeenCalledWith(vault.id, "~/Downloads/Chrome Passwords.csv", "browserCsv", {
      kind: "newGroup",
      parent: top,
      name: "Imported from browser",
    });
    expect((await personal()).unsavedChanges).toBe(true);
    const made = (await api.listGroups(vault.id)).children.find((g) => g.name === "Imported from browser");
    expect(made).toBeTruthy();

    const { entries } = await imported.mock.results[0]!.value;
    const deletedEntries = vi.spyOn(api, "deleteEntries");
    const deletedGroup = vi.spyOn(api, "deleteGroup");
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));

    expect(await screen.findByText(`Undid the import of “Chrome Passwords.csv”`)).toBeTruthy();
    expect(deletedEntries).toHaveBeenCalledWith(entries.map((entry: string) => ({ vault: vault.id, entry })));
    expect(deletedGroup).toHaveBeenCalledWith(vault.id, made!.id);
  });

  it("undoes an import without deleting a Group it made that holds an Entry put there since", async () => {
    const vault = await personal();
    renderCard(vault);
    await choose("~/Downloads/Chrome Passwords.csv");
    await screen.findByText("5 Entries will be added", undefined, SLOW);
    fireEvent.click(importButton());
    await screen.findByText(`Imported 5 Entries into “Imported from browser”`, undefined, SLOW);
    const made = (await api.listGroups(vault.id)).children.find((g) => g.name === "Imported from browser")!;
    await api.createEntry(vault.id, made.id, {
      title: "Added since", username: "", password: null, url: "", notes: "", tags: [], color: null,
      icon: { kind: "standard", number: 0 }, expires: null, customFields: [],
    });

    const deletedGroup = vi.spyOn(api, "deleteGroup");
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));

    expect(await screen.findByText(`Undid the import of “Chrome Passwords.csv”`)).toBeTruthy();
    expect(deletedGroup).not.toHaveBeenCalled();
    const kept = (await api.listGroups(vault.id)).children.find((g) => g.id === made.id);
    expect(kept?.totalEntries).toBe(1);
  });

  it("imports into the Group picked when no new Group is wanted, with Ctrl Enter from inside the card", async () => {
    const vault = await personal();
    const imported = vi.spyOn(api, "importCredentials");
    renderCard(vault);
    await choose("~/Downloads/Chrome Passwords.csv");
    await screen.findByText("5 Entries will be added", undefined, SLOW);
    fireEvent.click(screen.getByRole("switch", { name: "In a new Group" }));
    expect(screen.queryByRole("textbox", { name: "New Group's name" })).toBeNull();
    const top = (await api.listGroups(vault.id)).id;

    fireEvent.keyDown(screen.getByRole("switch", { name: "In a new Group" }), { key: "Enter", ctrlKey: true });

    await screen.findByText(/^Imported 5 Entries into/, undefined, SLOW);
    expect(imported).toHaveBeenCalledWith(vault.id, "~/Downloads/Chrome Passwords.csv", "browserCsv", { kind: "group", group: top });
  });

  it("closes on Escape", async () => {
    const vault = await personal();
    const onClose = vi.fn();
    renderCard(vault, onClose);

    fireEvent.keyDown(screen.getByRole("form", { name: `Import credentials into ${vault.name}` }), { key: "Escape" });

    expect(onClose).toHaveBeenCalled();
  });
});
