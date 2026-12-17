import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";

import { api, backend } from "@/api";
import { createQueryClient } from "@/api/queries";
import { TooltipProvider } from "@/kit";

import { ShellProvider } from "./state";
import { Toolbar } from "./Toolbar";

// The toolbar's save status over the mock backend: its popover saves or locks one Vault.

beforeAll(() => {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});

afterEach(() => {
  cleanup();
  (backend as unknown as { reset(): void }).reset();
});

async function statusPopover() {
  render(
    <QueryClientProvider client={createQueryClient()}>
      <TooltipProvider>
        <ShellProvider>
          <Toolbar />
        </ShellProvider>
      </TooltipProvider>
    </QueryClientProvider>,
  );
  fireEvent.click(await screen.findByTitle(/^Save status/));
}

describe("the save status popover", () => {
  it("locks one Vault and leaves the others open", async () => {
    const [personal, ...others] = (await api.getWorkspace()).vaults.filter((vault) => vault.state === "unlocked");
    await statusPopover();

    fireEvent.click(await screen.findByRole("button", { name: `Lock ${personal!.name}` }));

    await waitFor(async () => {
      const vaults = (await api.getWorkspace()).vaults;
      expect(vaults.find((vault) => vault.id === personal!.id)?.state).toBe("locked");
      for (const other of others) expect(vaults.find((vault) => vault.id === other.id)?.state).toBe("unlocked");
    });
  });

  it("saves one Vault with unsaved changes, and has nothing to save in one without", async () => {
    await api.setAutosave(false);
    const [personal, other] = (await api.getWorkspace()).vaults.filter((vault) => vault.state === "unlocked");
    const [entry] = await api.listEntries({ scope: { kind: "vault", vault: personal!.id }, search: "", sort: "title", reversed: false });
    await api.deleteEntry(personal!.id, entry!.id);
    await statusPopover();

    const save = await screen.findByRole("button", { name: `Save ${personal!.name}` });
    if (other) expect(screen.getByRole("button", { name: `Save ${other.name}` }).hasAttribute("disabled")).toBe(true);
    fireEvent.click(save);

    // The mock saves in 400 ms.
    await waitFor(async () => expect((await api.getWorkspace()).vaults.find((vault) => vault.id === personal!.id)?.unsavedChanges).toBe(false), {
      timeout: 2000,
    });
  });
});
