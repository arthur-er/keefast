import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClientProvider } from "@tanstack/react-query";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";

// The whole app over the mock backend, whose local Vault files the OS can't watch
// (`?mock=unwatched`): the Toolbar's save status says so and checks a Vault file on demand.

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
  window.history.replaceState(null, "", "/?mock=unwatched");
});

afterAll(() => window.history.replaceState(null, "", "/"));

afterEach(cleanup);

describe("the Toolbar's save status", { timeout: 30_000 }, () => {
  it("says a Vault file isn't watched, and checks it when asked", async () => {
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
    const check = vi.spyOn(api, "checkVaultFile");

    fireEvent.click(screen.getByTitle(/^Save status/));
    expect((await screen.findAllByText(/the OS can't watch its folder/)).length).toBeGreaterThan(0);
    fireEvent.click(screen.getByRole("button", { name: "Check Personal's Vault file for changes" }));

    await waitFor(() => expect(check).toHaveBeenCalledWith(0));
  });
});
