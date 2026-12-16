import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

// The whole app over the mock backend, on GitHub's History: what is asked before Restore and
// Delete, and copying from an earlier version without restoring it.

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

/** Loads the app afresh with GitHub selected and opens its History (Ctrl H), at its newest
 * earlier version. Returns the backend the app calls, to watch. */
async function history() {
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
  fireEvent.keyDown(window, { key: "h", ctrlKey: true });
  await screen.findByRole("button", { name: /Restore this version/ }, { timeout: 10_000 });
  return api;
}

const dialog = (name: RegExp) => screen.findByRole("dialog", { name });

describe("an Entry's History", SLOW, () => {
  it("asks before Restore, Cancel first, and restores nothing when cancelled", async () => {
    const api = await history();
    const restore = vi.spyOn(api, "restoreEntryVersion");

    fireEvent.click(screen.getByRole("button", { name: /Restore this version/ }));
    const asked = await dialog(/Restore this version\?/);
    expect(document.activeElement).toBe(within(asked).getByRole("button", { name: "Cancel" }));
    fireEvent.click(within(asked).getByRole("button", { name: "Cancel" }));

    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(restore).not.toHaveBeenCalled();
  });

  it("copies an earlier version's password from that version, without restoring it", async () => {
    const api = await history();
    const copy = vi.spyOn(api, "copyVersionField");
    const restore = vi.spyOn(api, "restoreEntryVersion");

    fireEvent.click(screen.getByRole("button", { name: "Copy Password" }));

    await waitFor(() => expect(copy).toHaveBeenCalledOnce());
    expect(copy.mock.calls[0]![3]).toEqual({ kind: "password" });
    expect(restore).not.toHaveBeenCalled();
  });

  it("deletes the version shown once confirmed, Cancel first", async () => {
    const api = await history();
    const remove = vi.spyOn(api, "deleteEntryVersions");
    const before = (await api.getEntryHistory(0, "e1")).length;

    const more = screen.getByRole("button", { name: "More for this version" });
    fireEvent.pointerDown(more, { button: 0, pointerType: "mouse" });
    fireEvent.click(await screen.findByRole("menuitem", { name: /Delete this version/ }));
    const asked = await dialog(/Delete this version\?/);
    expect(document.activeElement).toBe(within(asked).getByRole("button", { name: "Cancel" }));
    fireEvent.click(within(asked).getByRole("button", { name: "Delete" }));

    await waitFor(() => expect(remove).toHaveBeenCalledOnce());
    expect(remove.mock.calls[0]![2]).toHaveLength(1);
    expect(await api.getEntryHistory(0, "e1")).toHaveLength(before - 1);
  });
});
