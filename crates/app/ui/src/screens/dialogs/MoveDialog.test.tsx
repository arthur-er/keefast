import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { GroupNode } from "@/bindings";

const node = (id: string, children: GroupNode[] = [], bin = false): GroupNode => ({
  id, name: id, entryCount: 0, totalEntries: 0, isRecycleBin: bin, inRecycleBin: bin, isBrowserGroup: false, children,
  icon: { kind: "standard", number: 48 },
});
const tree = node("Personal", [node("Email", [node("Work mail")]), node("Finance"), node("Recycle Bin", [], true)]);

vi.mock("@/api", () => ({
  api: {
    listGroups: vi.fn(() => Promise.resolve(tree)),
    getEntry: vi.fn(() => new Promise(() => {})),
    moveEntries: vi.fn(() => Promise.resolve({ done: [{ vault: 0, entry: "a" }, { vault: 0, entry: "b" }], skipped: [] })),
    moveGroup: vi.fn(() => Promise.resolve(null)),
  },
  errorMessage: String,
}));

const { MoveDialog } = await import("./MoveDialog");
const { ShellProvider } = await import("@/shell/state");
const { api } = await import("@/api");

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

const show = (overlay: Parameters<typeof MoveDialog>[0]["overlay"], onClose = vi.fn()) =>
  render(
    <QueryClientProvider client={new QueryClient()}>
      <ShellProvider>
        <MoveDialog overlay={overlay} onClose={onClose} />
      </ShellProvider>
    </QueryClientProvider>,
  );

describe("Move to Group…", () => {
  it("moves several Entries at once to the Group typed and picked with Enter", async () => {
    const entries = [{ vault: 0, entry: "a" }, { vault: 0, entry: "b" }];
    show({ kind: "move", vault: 0, item: { kind: "entries", entries } });
    await screen.findByRole("option", { name: /Finance/ });
    // The Recycle Bin is no place to move to: deleting is how Entries get there.
    expect(screen.queryByRole("option", { name: /Recycle Bin/ })).toBeNull();

    const find = screen.getByRole("combobox", { name: "Find a Group" });
    fireEvent.change(find, { target: { value: "fin" } });
    fireEvent.keyDown(find, { key: "Enter" });
    await waitFor(() => expect(api.moveEntries).toHaveBeenCalledWith(0, entries, "Finance"));
  });
});

describe("Move Group…", () => {
  it("offers neither the Group itself nor its subgroups, and moves it with a click", async () => {
    show({ kind: "move", vault: 0, item: { kind: "group", group: "Email" } });
    await screen.findByRole("option", { name: /Finance/ });
    expect(screen.queryByRole("option", { name: /Email/ })).toBeNull();
    expect(screen.queryByRole("option", { name: /Work mail/ })).toBeNull();

    fireEvent.click(screen.getByRole("option", { name: /Finance/ }));
    await waitFor(() => expect(api.moveGroup).toHaveBeenCalledWith(0, "Email", "Finance"));
  });
});
