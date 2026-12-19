import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

// The whole app over the mock backend, in General Settings: Back, Reset all shortcuts, a wait the
// user types, and connecting another Dropbox account.

beforeAll(() => {
  window.matchMedia ??= ((query: string) => ({
    matches: false,
    media: query,
    onchange: null,
    addEventListener: () => {},
    removeEventListener: () => {},
    addListener: () => {},
    removeListener: () => {},
    dispatchEvent: () => false,
  })) as typeof window.matchMedia;
  Element.prototype.scrollIntoView ??= () => {};
});

afterEach(cleanup);

/** Loading the whole app afresh is slow while the rest of the suite runs beside it. */
const SLOW = { timeout: 30_000 };

/** Loads the app afresh with GitHub selected; `before` runs on the backend before Settings open
 * (Ctrl ,). Returns the backend the app calls, to watch. */
async function settings(before?: (api: typeof import("@/api").api) => Promise<unknown>) {
  vi.resetModules();
  const { createQueryClient } = await import("@/api/queries");
  const { App } = await import("@/App");
  const { TooltipProvider } = await import("@/kit");
  const { api } = await import("@/api");
  render(
    <QueryClientProvider client={createQueryClient()}>
      <TooltipProvider>
        <App />
      </TooltipProvider>
    </QueryClientProvider>,
  );
  await screen.findByRole("heading", { name: "GitHub" }, { timeout: 10_000 });
  await before?.(api);
  fireEvent.keyDown(window, { key: ",", ctrlKey: true });
  await screen.findByRole("button", { name: "Back" }, { timeout: 10_000 });
  return api;
}

describe("General Settings", SLOW, () => {
  it("goes back to the Vault with Back", async () => {
    await settings();

    fireEvent.click(screen.getByRole("button", { name: "Back" }));

    expect(await screen.findByRole("heading", { name: "GitHub" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Back" })).toBeNull();
  });

  it("resets every changed shortcut once confirmed, Cancel first", async () => {
    const api = await settings((backend) => backend.setShortcut("history", "Ctrl J"));
    const set = vi.spyOn(api, "setShortcut");
    // The shortcuts card comes once the settings are read.
    const reset = await screen.findByRole("button", { name: "Reset all shortcuts" }, { timeout: 10_000 });
    await waitFor(() => expect(reset.hasAttribute("disabled")).toBe(false));

    fireEvent.click(reset);
    const asked = await screen.findByRole("dialog", { name: /Reset all shortcuts\?/ });
    expect(document.activeElement).toBe(within(asked).getByRole("button", { name: "Cancel" }));
    fireEvent.click(within(asked).getByRole("button", { name: "Reset" }));

    await waitFor(() => expect(set).toHaveBeenCalledWith("history", null));
    // The dialog, which hides the rest of the app, closes only once the settings are read again:
    // slower than waitFor's second while the rest of the suite runs beside it (#255).
    await waitFor(() => expect(screen.getByRole("button", { name: "Reset all shortcuts" }).hasAttribute("disabled")).toBe(true), {
      timeout: 10_000,
    });
  });

  it("takes a wait the user types for the idle lock, in minutes when no unit is given", async () => {
    const api = await settings();
    const set = vi.spyOn(api, "setIdleLockAfter");

    fireEvent.pointerDown(screen.getByRole("button", { name: /^Lock after:/ }), { button: 0, pointerType: "mouse" });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Custom…" }));
    const field = await screen.findByLabelText(/^Lock after, as/);
    fireEvent.change(field, { target: { value: "45" } });
    fireEvent.keyDown(field, { key: "Enter" });

    await waitFor(() => expect(set).toHaveBeenCalledWith(45 * 60));
  });

  it("connects another Dropbox account from the one connected", async () => {
    const api = await settings();
    const another = vi.spyOn(api, "dropboxConnectAnother");

    fireEvent.click(await screen.findByRole("button", { name: "Use another account…" }));

    await waitFor(() => expect(another).toHaveBeenCalledOnce());
  });
});
