import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/api", () => ({
  api: {
    deleteEntry: vi.fn(() => new Promise(() => {})),
    deleteEntries: vi.fn(() => Promise.resolve({ done: [], skipped: [] })),
    restoreEntries: vi.fn(() => Promise.resolve({ done: [], skipped: [] })),
    getEntry: vi.fn(() => new Promise(() => {})),
    listGroups: () => new Promise(() => {}),
    getWorkspace: () => new Promise(() => {}),
  },
  errorMessage: String,
}));

const { DeleteDialog, deleteEntry } = await import("./DeleteDialog");
const { api } = await import("@/api");
const { dismissToast, Toaster } = await import("@/kit/Toast");

afterEach(() => {
  act(() => dismissToast());
  cleanup();
  vi.clearAllMocks();
});

describe("deleting for good", () => {
  it("starts on Cancel, so neither Enter nor Escape deletes", () => {
    render(
      <QueryClientProvider client={new QueryClient()}>
        <DeleteDialog overlay={{ kind: "delete", vault: 0, item: { kind: "entry", entry: "e1" } }} onClose={() => {}} />
      </QueryClientProvider>,
    );
    const remove = screen.getByRole("button", { name: /Delete for good/ });

    expect(document.activeElement).toBe(screen.getByRole("button", { name: /^Cancel/ }));
    expect(document.activeElement).not.toBe(remove);
    // No key is shown on it, as none presses it.
    expect(remove.querySelector("kbd")).toBeNull();
    expect(api.deleteEntry).not.toHaveBeenCalled();
  });
});

describe("Undo after moving an Entry to the Recycle Bin", () => {
  it("offers Undo in the toast, which restores the Entry", async () => {
    vi.mocked(api.getEntry).mockResolvedValueOnce({ deletesForGood: false } as never);
    vi.mocked(api.deleteEntry).mockResolvedValueOnce(null as never);
    render(<Toaster />);
    const shell = { openOverlay: vi.fn() } as never;

    await act(() => deleteEntry(0, "e1", shell));

    expect(api.deleteEntry).toHaveBeenCalledWith(0, "e1");
    expect(screen.getByText("Moved to the Recycle Bin")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(api.restoreEntries).toHaveBeenCalledWith([{ vault: 0, entry: "e1" }]));
  });
});

describe("deleting several Entries when some go for good", () => {
  const overlay = {
    kind: "delete" as const,
    vault: 0,
    item: { kind: "entries" as const, entries: [{ vault: 0, entry: "a" }, { vault: 0, entry: "b" }], forGood: 1 },
  };

  it("says how many go for good, starts on Cancel, and deletes them all in one action", async () => {
    const onClose = vi.fn();
    render(
      <QueryClientProvider client={new QueryClient()}>
        <DeleteDialog overlay={overlay} onClose={onClose} />
      </QueryClientProvider>,
    );
    expect(screen.getByText("Delete 2 Entries?")).toBeTruthy();
    expect(screen.getByText(/1 Entry will be deleted for good/)).toBeTruthy();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: /^Cancel/ }));

    fireEvent.click(screen.getByRole("button", { name: /Delete for good/ }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(api.deleteEntries).toHaveBeenCalledTimes(1);
    expect(api.deleteEntries).toHaveBeenCalledWith(overlay.item.entries);
  });
});
