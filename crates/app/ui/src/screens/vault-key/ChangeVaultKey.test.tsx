import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";

import { api } from "@/api";
import { createQueryClient } from "@/api/queries";
import { TooltipProvider } from "@/kit";

import { ChangeVaultKey } from "./ChangeVaultKey";

// Over the mock backend: the Caps Lock warning is wired to the new master password (the warning
// itself is tested in kit/MasterPassword.test.tsx).

beforeAll(() => {
  // The Switch measures itself, which jsdom can't.
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});

afterEach(cleanup);

describe("changing the master key", () => {
  it("warns while Caps Lock is on as the new master password is typed", async () => {
    const vault = (await api.getWorkspace()).vaults.find((v) => v.state === "unlocked")!;
    render(
      <QueryClientProvider client={createQueryClient()}>
        <TooltipProvider>
          <ChangeVaultKey vault={vault.id} onClose={() => {}} />
        </TooltipProvider>
      </QueryClientProvider>,
    );
    fireEvent.click(await screen.findByRole("switch", { name: "Set a new master key" }));
    const input = screen.getByLabelText("Master password");

    fireEvent.keyDown(input, { key: "A", modifierCapsLock: true });

    expect(screen.getByText("Caps Lock is on")).toBeTruthy();
  });
});
