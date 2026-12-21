import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

import { api } from "@/api";
import { createQueryClient } from "@/api/queries";
import type { VaultSummary } from "@/bindings";
import { TooltipProvider } from "@/kit";
import { ChangeVaultKey } from "@/screens/vault-key/ChangeVaultKey";

import { MergeVaultFileCard, OTHER_KEY } from "./MergeVaultFile";

// Over the mock backend, whose Merge takes a moment as key derivation does: the file is picked
// in Rust's dialog, its Master key asked for when it isn't the Vault's, and what the Merge
// changed shown once it is done.

const SLOW = { timeout: 3000 };

beforeAll(() => {
  // The Switch measures itself, which jsdom can't.
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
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
    <TooltipProvider>
      <MergeVaultFileCard vault={vault.id} name={vault.name} onClose={onClose} />
    </TooltipProvider>,
  );
}

const pick = (path: string) => vi.spyOn(api, "chooseVaultFileToMerge").mockResolvedValue(path);
const mergeButton = () => screen.getByRole("button", { name: /^Merge/ });

describe("Merging another Vault file", () => {
  it("can't Merge until a Vault file is chosen in the dialog", async () => {
    const vault = await personal();
    pick("~/Backups/Personal (old laptop).kdbx");
    renderCard(vault);

    expect(mergeButton()).toHaveProperty("disabled", true);
    fireEvent.click(screen.getByRole("button", { name: "Choose…" }));

    expect(await screen.findByText("~/Backups/Personal (old laptop).kdbx")).toBeTruthy();
    expect(mergeButton()).toHaveProperty("disabled", false);
  });

  it("Merges with the Vault's own Master key, shows Merging… meanwhile, then what changed", async () => {
    const vault = await personal();
    pick("~/Backups/Personal (old laptop).kdbx");
    const merge = vi.spyOn(api, "mergeVaultFile");
    renderCard(vault);
    fireEvent.click(screen.getByRole("button", { name: "Choose…" }));
    await screen.findByText("~/Backups/Personal (old laptop).kdbx");

    fireEvent.click(mergeButton());

    expect(await screen.findByText("Merging…")).toBeTruthy();
    expect(merge).toHaveBeenCalledWith(vault.id, "~/Backups/Personal (old laptop).kdbx", null);
    const changes = await screen.findByRole("list", { name: "What the Merge changed" }, SLOW);
    expect(changes.textContent).toContain("2 Entries added");
    expect(changes.textContent).toContain("1 Entry updated");
    expect(screen.getByText(`Merged “Personal (old laptop).kdbx” into “${vault.name}”`)).toBeTruthy();
    // The Merge waits to be saved, like any edit.
    expect((await personal()).unsavedChanges).toBe(true);
  });

  it("asks for the file's Master key when the Vault's doesn't open it, then Merges with it", async () => {
    const vault = await personal();
    pick("~/Backups/other-key.kdbx");
    const merge = vi.spyOn(api, "mergeVaultFile");
    renderCard(vault);
    fireEvent.click(screen.getByRole("button", { name: "Choose…" }));
    await screen.findByText("~/Backups/other-key.kdbx");

    fireEvent.click(mergeButton());

    expect(await screen.findByText(OTHER_KEY, {}, SLOW)).toBeTruthy();
    expect(screen.getByRole("switch", { name: "It has another Master key" }).getAttribute("aria-checked")).toBe("true");
    const password = screen.getByLabelText("Its master password");
    await waitFor(() => expect(document.activeElement).toBe(password));

    fireEvent.change(password, { target: { value: "the other one" } });
    fireEvent.click(mergeButton());

    expect(await screen.findByRole("list", { name: "What the Merge changed" }, SLOW)).toBeTruthy();
    expect(merge).toHaveBeenLastCalledWith(vault.id, "~/Backups/other-key.kdbx", { password: "the other one", keyFile: null });
  });

  it("refuses a wrong key as unlocking does", async () => {
    const vault = await personal();
    pick("~/Backups/other-key.kdbx");
    renderCard(vault);
    fireEvent.click(screen.getByRole("button", { name: "Choose…" }));
    await screen.findByText("~/Backups/other-key.kdbx");
    fireEvent.click(screen.getByRole("switch", { name: "It has another Master key" }));
    fireEvent.change(screen.getByLabelText("Its master password"), { target: { value: "wrong" } });

    fireEvent.click(mergeButton());

    expect(await screen.findByText("Wrong master password or Key file.", {}, SLOW)).toBeTruthy();
    expect(screen.queryByRole("list", { name: "What the Merge changed" })).toBeNull();
  });

  it("refuses the Vault's own file, and a file that isn't a Vault, in keefast's words", async () => {
    const vault = await personal();
    const chosen = pick(vault.location.path);
    renderCard(vault);
    fireEvent.click(screen.getByRole("button", { name: "Choose…" }));
    await screen.findByText(vault.location.path);
    fireEvent.click(mergeButton());
    expect(await screen.findByText(/This is the Vault's own Vault file/)).toBeTruthy();

    chosen.mockResolvedValue("~/Documents/notes.txt");
    fireEvent.click(screen.getByRole("button", { name: "Choose…" }));
    await screen.findByText("~/Documents/notes.txt");
    fireEvent.click(mergeButton());
    expect(await screen.findByText(/This file isn't a Vault file/)).toBeTruthy();
  });

  it("says when the file held nothing the Vault lacked", async () => {
    const vault = await personal();
    pick("~/Backups/same.kdbx");
    renderCard(vault);
    fireEvent.click(screen.getByRole("button", { name: "Choose…" }));
    await screen.findByText("~/Backups/same.kdbx");

    fireEvent.click(mergeButton());

    expect(await screen.findByText("Nothing to Merge from “same.kdbx”", {}, SLOW)).toBeTruthy();
    expect(screen.getByText(`“${vault.name}” already had everything that file holds.`)).toBeTruthy();
  });

  it("closes with Done once Merged", async () => {
    const vault = await personal();
    pick("~/Backups/same.kdbx");
    const onClose = vi.fn();
    renderCard(vault, onClose);
    fireEvent.click(screen.getByRole("button", { name: "Choose…" }));
    await screen.findByText("~/Backups/same.kdbx");
    fireEvent.click(mergeButton());

    fireEvent.click(await screen.findByRole("button", { name: "Done" }, SLOW));

    expect(onClose).toHaveBeenCalled();
  });

  it("takes Ctrl Enter only from inside its card, with the change-key card open beside it", async () => {
    const vault = await personal();
    pick("~/Backups/Personal (old laptop).kdbx");
    const merge = vi.spyOn(api, "mergeVaultFile").mockResolvedValue({ changes: [] });
    const changeKey = vi.spyOn(api, "changeVaultKey").mockResolvedValue(null);
    // As Vault settings shows them: the Merge card in General, the change-key card in Security.
    render(
      <QueryClientProvider client={createQueryClient()}>
        <TooltipProvider>
          <MergeVaultFileCard vault={vault.id} name={vault.name} onClose={() => {}} />
          <ChangeVaultKey vault={vault.id} onClose={() => {}} />
        </TooltipProvider>
      </QueryClientProvider>,
    );
    const mergeCard = screen.getByRole("form", { name: `Merge another Vault file into ${vault.name}` });
    fireEvent.click(within(mergeCard).getByRole("button", { name: "Choose…" }));
    await screen.findByText("~/Backups/Personal (old laptop).kdbx");
    fireEvent.click(await screen.findByRole("switch", { name: "Set a new master key" }));
    const masterPassword = screen.getByLabelText("Master password");
    fireEvent.change(masterPassword, { target: { value: "a new master password" } });
    fireEvent.change(screen.getByLabelText("Repeat the master password"), { target: { value: "a new master password" } });

    fireEvent.keyDown(masterPassword, { key: "Enter", ctrlKey: true });

    await waitFor(() => expect(changeKey).toHaveBeenCalledTimes(1));
    expect(merge).not.toHaveBeenCalled();

    fireEvent.keyDown(within(mergeCard).getByRole("switch", { name: "It has another Master key" }), { key: "Enter", ctrlKey: true });

    await waitFor(() => expect(merge).toHaveBeenCalledTimes(1));
    expect(changeKey).toHaveBeenCalledTimes(1);
  });
});
