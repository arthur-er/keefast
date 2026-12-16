import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { EntryDetail } from "@/bindings";

// One Entry's Agent settings and Hidden from Agents mark, held in the test's hands.
const vault = vi.hoisted(() => ({
  pairings: [] as { id: string; name: string; group: string; scope: string[]; canCreate: boolean }[],
  marked: false,
  byGroup: false,
}));

vi.mock("@/api", () => ({
  errorMessage: (error: unknown) => (error instanceof Error ? error.message : String(error)),
  api: {
    // As the backend answers: no pairing reaches an Entry while it is hidden.
    getEntryAgentAccess: vi.fn(async () => ({
      pairings: vault.marked || vault.byGroup ? [] : vault.pairings,
      decisions: [],
      allowedHosts: [],
      agentsMayReveal: false,
    })),
    getEntryHiddenFromAgents: vi.fn(async () => ({ marked: vault.marked, byGroup: vault.byGroup })),
    setEntryHiddenFromAgents: vi.fn(async (_vault: number, _entry: string, hidden: boolean) => {
      vault.marked = hidden;
      return null;
    }),
  },
}));

const { AgentAccess } = await import("./AgentAccess");
const { api } = await import("@/api");

const entry = { vault: 1, id: "e1", title: "Bank login" } as EntryDetail;

function show() {
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <AgentAccess entry={entry} />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  vault.pairings = [{ id: "p1", name: "claude", group: "claude", scope: ["root"], canCreate: false }];
  vault.marked = false;
  vault.byGroup = false;
});

afterEach(() => {
  cleanup();
  vi.mocked(api.setEntryHiddenFromAgents).mockClear();
});

describe("Hidden from Agents in the Entry editor's Agents section", () => {
  it("marks an Entry a pairing reaches, and then shows only the mark", async () => {
    show();
    const mark = await screen.findByRole("switch", { name: "Hidden from Agents" });
    expect(mark.getAttribute("aria-checked")).toBe("false");
    expect(screen.getByRole("button", { name: "Program" })).toBeTruthy();

    fireEvent.click(mark);

    await waitFor(() => expect(api.setEntryHiddenFromAgents).toHaveBeenCalledWith(1, "e1", true));
    await waitFor(() =>
      expect(screen.getByRole("switch", { name: "Hidden from Agents" }).getAttribute("aria-checked")).toBe("true"),
    );
    expect(screen.queryByRole("button", { name: "Program" })).toBeNull();
    expect(screen.queryByRole("switch", { name: "Agents may reveal" })).toBeNull();
  });

  it("still shows a hidden Entry's section, which no pairing reaches, so the mark can be cleared", async () => {
    vault.marked = true;
    show();
    const mark = await screen.findByRole("switch", { name: "Hidden from Agents" });
    expect(mark.getAttribute("aria-checked")).toBe("true");

    fireEvent.click(mark);

    await waitFor(() => expect(api.setEntryHiddenFromAgents).toHaveBeenCalledWith(1, "e1", false));
  });

  it("says an Entry in a hidden Group is hidden whatever its own mark says", async () => {
    vault.byGroup = true;
    show();

    const mark = await screen.findByRole("switch", { name: "Hidden from Agents" });

    expect(mark.getAttribute("aria-checked")).toBe("false");
    expect(screen.getByText(/Its Group is Hidden from Agents/)).toBeTruthy();
  });

  it("shows nothing for an Entry no pairing reaches and nobody hid", async () => {
    vault.pairings = [];
    show();
    await waitFor(() => expect(api.getEntryHiddenFromAgents).toHaveBeenCalled());
    expect(screen.queryByText("Agents")).toBeNull();
  });
});
