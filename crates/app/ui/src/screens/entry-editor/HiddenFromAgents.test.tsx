import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { EntryDetail } from "@/bindings";

// One Entry's Agent settings and Hidden from Agents mark, held in the test's hands.
const vault = vi.hoisted(() => ({
  pairings: [] as { id: string; name: string; group: string; scope: string[]; canCreate: boolean }[],
  marked: false,
  byGroup: false,
  alwaysAsk: false,
  // The Vault's Agent settings: whether Agents are in use in it at all.
  agentGroup: null as string | null,
  agentPairings: [] as { id: string; name: string; group: string; scope: string[]; canCreate: boolean }[],
  gateways: [] as { id: string; name: string; group: string; scope: string[]; canCreate: boolean }[],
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
      alwaysAsk: vault.alwaysAsk,
    })),
    getAgentSettings: vi.fn(async () => ({
      agentGroup: vault.agentGroup,
      agentGroupName: vault.agentGroup,
      groups: [],
      pairings: vault.agentPairings,
      gateways: vault.gateways,
      hiddenGroups: [],
    })),
    getEntryHiddenFromAgents: vi.fn(async () => ({ marked: vault.marked, byGroup: vault.byGroup })),
    setEntryHiddenFromAgents: vi.fn(async (_vault: number, _entry: string, hidden: boolean) => {
      vault.marked = hidden;
      return null;
    }),
    setEntryAlwaysAsk: vi.fn(async (_vault: number, _entry: string, alwaysAsk: boolean) => {
      vault.alwaysAsk = alwaysAsk;
      return null;
    }),
  },
}));

const { AgentAccess } = await import("./AgentAccess");
const { api } = await import("@/api");

const entry = { vault: 1, id: "e1", title: "Bank login" } as EntryDetail;

function show() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <QueryClientProvider client={client}>
      <AgentAccess entry={entry} />
    </QueryClientProvider>,
  );
  return client;
}

beforeEach(() => {
  vault.pairings = [{ id: "p1", name: "claude", group: "claude", scope: ["root"], canCreate: false }];
  vault.marked = false;
  vault.byGroup = false;
  vault.alwaysAsk = false;
  vault.agentGroup = "agents";
  vault.agentPairings = vault.pairings;
  vault.gateways = [];
});

afterEach(() => {
  cleanup();
  vi.mocked(api.setEntryHiddenFromAgents).mockClear();
  vi.mocked(api.setEntryAlwaysAsk).mockClear();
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

  it("shows the mark on an Entry no pairing reaches, in a Vault where Agents are in use", async () => {
    vault.pairings = [];
    for (const inUse of [
      { agentGroup: "agents", agentPairings: [], gateways: [] },
      { agentGroup: null, agentPairings: [{ id: "p1", name: "claude", group: "claude", scope: [], canCreate: false }], gateways: [] },
      { agentGroup: null, agentPairings: [], gateways: [{ id: "g1", name: "agentes", group: "agentes", scope: [], canCreate: false }] },
    ]) {
      Object.assign(vault, inUse);
      show();

      const mark = await screen.findByRole("switch", { name: "Hidden from Agents" });

      expect(mark.getAttribute("aria-checked")).toBe("false");
      expect(screen.getByText("Agents")).toBeTruthy();
      cleanup();
    }
  });

  it("shows nothing in a Vault with no Agent group and no pairing", async () => {
    vault.pairings = [];
    vault.agentGroup = null;
    vault.agentPairings = [];
    const client = show();
    // Everything the section is decided from has come back.
    await waitFor(() => expect(client.isFetching()).toBe(0));
    expect(client.getQueryData(["agentSettings", 1])).toBeDefined();
    expect(screen.queryByText("Agents")).toBeNull();
    expect(screen.queryByRole("switch", { name: "Hidden from Agents" })).toBeNull();
  });

  it("keeps an Always ask mark on a hidden Entry, says it asks nothing while hidden, and clears it", async () => {
    vault.marked = true;
    vault.alwaysAsk = true;
    show();

    const mark = await screen.findByRole("switch", { name: "Always ask" });
    expect(mark.getAttribute("aria-checked")).toBe("true");
    expect(screen.getByText("Asks nothing while Hidden from Agents")).toBeTruthy();
    expect(screen.getByRole("switch", { name: "Hidden from Agents" }).getAttribute("aria-checked")).toBe("true");
    fireEvent.click(mark);

    await waitFor(() => expect(api.setEntryAlwaysAsk).toHaveBeenCalledWith(1, "e1", false));
    await waitFor(() => expect(screen.queryByRole("switch", { name: "Always ask" })).toBeNull());
  });

  it("doesn't offer Always ask on a hidden Entry that isn't marked so", async () => {
    vault.marked = true;
    show();

    await screen.findByRole("switch", { name: "Hidden from Agents" });

    expect(screen.queryByRole("switch", { name: "Always ask" })).toBeNull();
  });

  it("offers Always ask wherever it offers Hidden from Agents on an Entry no pairing reaches", async () => {
    vault.pairings = [];
    show();

    const mark = await screen.findByRole("switch", { name: "Always ask" });
    expect(mark.getAttribute("aria-checked")).toBe("false");
    expect(screen.getByRole("switch", { name: "Hidden from Agents" })).toBeTruthy();
    fireEvent.click(mark);

    await waitFor(() => expect(api.setEntryAlwaysAsk).toHaveBeenCalledWith(1, "e1", true));
  });

  it("offers neither in a Vault where Agents aren't in use", async () => {
    vault.pairings = [];
    vault.agentGroup = null;
    vault.agentPairings = [];
    const client = show();
    await waitFor(() => expect(client.isFetching()).toBe(0));

    expect(screen.queryByRole("switch", { name: "Always ask" })).toBeNull();
  });
});
