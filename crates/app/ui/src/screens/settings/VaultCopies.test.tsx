import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

import { api } from "@/api";
import { createQueryClient } from "@/api/queries";
import type { VaultSummary } from "@/bindings";
import { TooltipProvider } from "@/kit";

import { AS_IT_IS_NOW, BackupVaultCard, ExportVaultCard, UNDERSTOOD, UNENCRYPTED_WARNING } from "./VaultCopies";

// Over the mock backend: the file is picked in Rust's dialog, and Rust writes the copy. An
// unencrypted export is asked for only once the user has ticked that they understand the risk.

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

function renderIn(card: React.ReactNode) {
  render(
    <QueryClientProvider client={createQueryClient()}>
      <TooltipProvider>{card}</TooltipProvider>
    </QueryClientProvider>,
  );
}

const exportButton = () => screen.getByRole("button", { name: /^Export/ });
const understood = () => screen.getByRole("checkbox", { name: UNDERSTOOD });

describe("Exporting a Vault unencrypted", () => {
  it("warns that the file is unencrypted and writes nothing until the user says they understand", async () => {
    const vault = await personal();
    const choose = vi.spyOn(api, "chooseVaultCopyFile");
    const write = vi.spyOn(api, "exportVault");
    renderIn(<ExportVaultCard vault={vault.id} name={vault.name} onClose={() => {}} />);

    expect(screen.getByRole("note").textContent).toContain(UNENCRYPTED_WARNING);
    expect(screen.getByText(AS_IT_IS_NOW, { exact: false })).toBeTruthy();
    expect(exportButton()).toHaveProperty("disabled", true);
    // Submitting the form some other way, such as Enter, writes nothing either.
    fireEvent.submit(exportButton().closest("form")!);
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(choose).not.toHaveBeenCalled();
    expect(write).not.toHaveBeenCalled();
  });

  it("asks where once the user understands, and Rust writes the CSV there", async () => {
    const vault = await personal();
    const choose = vi.spyOn(api, "chooseVaultCopyFile").mockResolvedValue("~/Desktop/personal.csv");
    const write = vi.spyOn(api, "exportVault");
    renderIn(<ExportVaultCard vault={vault.id} name={vault.name} onClose={() => {}} />);

    fireEvent.click(understood());
    fireEvent.click(exportButton());

    expect(await screen.findByText("Exported a CSV to “personal.csv”")).toBeTruthy();
    expect(choose).toHaveBeenCalledWith(vault.id, "csv", null);
    expect(write).toHaveBeenCalledWith(vault.id, "~/Desktop/personal.csv", "csv");
  });

  it("writes the emergency sheet when it is chosen", async () => {
    const vault = await personal();
    vi.spyOn(api, "chooseVaultCopyFile").mockResolvedValue("~/Desktop/sheet.html");
    const write = vi.spyOn(api, "exportVault");
    renderIn(<ExportVaultCard vault={vault.id} name={vault.name} onClose={() => {}} />);

    fireEvent.click(screen.getByRole("radio", { name: "Emergency sheet" }));
    fireEvent.click(understood());
    fireEvent.click(exportButton());

    expect(await screen.findByText("Saved an emergency sheet to “sheet.html”")).toBeTruthy();
    expect(write).toHaveBeenCalledWith(vault.id, "~/Desktop/sheet.html", "emergencySheet");
  });

  it("writes nothing when the file dialog is cancelled", async () => {
    const vault = await personal();
    const choose = vi.spyOn(api, "chooseVaultCopyFile").mockResolvedValue(null);
    const write = vi.spyOn(api, "exportVault");
    renderIn(<ExportVaultCard vault={vault.id} name={vault.name} onClose={() => {}} />);

    fireEvent.click(understood());
    fireEvent.click(exportButton());

    await waitFor(() => expect(choose).toHaveBeenCalled());
    expect(write).not.toHaveBeenCalled();
    expect(exportButton()).toHaveProperty("disabled", false);
  });

  it("asks again for the next file", async () => {
    const vault = await personal();
    vi.spyOn(api, "chooseVaultCopyFile").mockResolvedValue("~/Desktop/personal.csv");
    renderIn(<ExportVaultCard vault={vault.id} name={vault.name} onClose={() => {}} />);
    fireEvent.click(understood());
    fireEvent.click(exportButton());

    fireEvent.click(await screen.findByRole("button", { name: "Another…" }));

    expect(understood()).toHaveProperty("checked", false);
    expect(exportButton()).toHaveProperty("disabled", true);
  });

  it("says why when the Vault's own file is picked", async () => {
    const vault = await personal();
    vi.spyOn(api, "chooseVaultCopyFile").mockResolvedValue(vault.location.path);
    renderIn(<ExportVaultCard vault={vault.id} name={vault.name} onClose={() => {}} />);

    fireEvent.click(understood());
    fireEvent.click(exportButton());

    expect((await screen.findByRole("alert")).textContent).toContain("This is the Vault's own Vault file.");
  });
});

describe("Saving an encrypted copy", () => {
  it("saves the whole Vault where the user picked", async () => {
    const vault = await personal();
    const choose = vi.spyOn(api, "chooseVaultCopyFile").mockResolvedValue("~/Backups/personal copy.kdbx");
    const save = vi.spyOn(api, "saveVaultCopy");
    renderIn(<BackupVaultCard vault={vault.id} name={vault.name} onClose={() => {}} />);

    expect(screen.getByText(AS_IT_IS_NOW, { exact: false })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Save copy…" }));

    expect(await screen.findByText("Saved an encrypted copy to “personal copy.kdbx”", {}, SLOW)).toBeTruthy();
    expect(choose).toHaveBeenCalledWith(vault.id, "kdbx", null);
    expect(save).toHaveBeenCalledWith(vault.id, "~/Backups/personal copy.kdbx", null);
  });

  it("copies one Group only once it is chosen", async () => {
    const vault = await personal();
    const groups = await api.listGroups(vault.id);
    const finance = groups.children.find((group) => !group.isRecycleBin)!;
    vi.spyOn(api, "chooseVaultCopyFile").mockResolvedValue("~/Backups/group.kdbx");
    const save = vi.spyOn(api, "saveVaultCopy");
    renderIn(<BackupVaultCard vault={vault.id} name={vault.name} onClose={() => {}} />);

    fireEvent.click(screen.getByRole("switch", { name: "Only one Group" }));
    expect(screen.getByRole("button", { name: "Save copy…" })).toHaveProperty("disabled", true);
    fireEvent.pointerDown(await screen.findByRole("button", { name: /^Group to copy/ }), { button: 0, ctrlKey: false });
    fireEvent.click(await screen.findByRole("menuitemradio", { name: finance.name }));
    fireEvent.click(screen.getByRole("button", { name: "Save copy…" }));

    expect(await screen.findByText(`Saved a copy of “${finance.name}” to “group.kdbx”`, {}, SLOW)).toBeTruthy();
    expect(save).toHaveBeenCalledWith(vault.id, "~/Backups/group.kdbx", finance.id);
  });
});
