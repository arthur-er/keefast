import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { AgentSettingsView } from "@/bindings";

// The Vault's Agent settings, held in the test's hands.
const vault = vi.hoisted(() => ({ settings: null as AgentSettingsView | null }));

vi.mock("@/api", () => ({
  errorMessage: (error: unknown) => (error instanceof Error ? error.message : String(error)),
  onEvent: vi.fn(),
  api: {
    getAgentSettings: vi.fn(async () => vault.settings),
    setGroupHiddenFromAgents: vi.fn(async () => null),
  },
}));

const { HiddenFromAgentsItem } = await import("./GroupActions");
const { ContextMenu, ContextMenuContent, ContextMenuTrigger } = await import("@/kit");
const { api } = await import("@/api");

const none: AgentSettingsView = {
  agentGroup: null,
  agentGroupName: null,
  defaultAgentPolicy: "ask",
  groups: [
    { id: "root", name: "Vault", path: "", depth: 0 },
    { id: "dev", name: "Dev", path: "Dev", depth: 1 },
    { id: "github", name: "GitHub", path: "Dev/GitHub", depth: 2 },
  ],
  pairings: [],
  gateways: [],
  hiddenGroups: [],
};

/** Opens the right-click menu of the Group `group`, holding only the Hidden from Agents item. */
async function openMenu(group: string) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <QueryClientProvider client={client}>
      <ContextMenu>
        <ContextMenuTrigger>
          <div>the Group</div>
        </ContextMenuTrigger>
        <ContextMenuContent>
          <HiddenFromAgentsItem vault={1} group={group} />
        </ContextMenuContent>
      </ContextMenu>
    </QueryClientProvider>,
  );
  fireEvent.contextMenu(screen.getByText("the Group"));
  await waitFor(() => expect(client.isFetching()).toBe(0));
  await waitFor(() => expect(client.getQueryData(["agentSettings", 1])).toBeDefined());
}

afterEach(() => {
  cleanup();
  vi.mocked(api.setGroupHiddenFromAgents).mockClear();
});

describe("Hidden from Agents in a Group's right-click menu", () => {
  it("is offered where Agents are in use, and marks the Group", async () => {
    vault.settings = { ...none, agentGroup: "dev" };
    await openMenu("github");

    fireEvent.click(await screen.findByRole("menuitem", { name: "Hidden from Agents" }));

    await waitFor(() => expect(api.setGroupHiddenFromAgents).toHaveBeenCalledWith(1, "github", true));
  });

  it("isn't offered in a Vault with no Agent group and no pairing", async () => {
    vault.settings = none;
    await openMenu("github");

    expect(screen.queryByRole("menuitem", { name: /Hidden from Agents/ })).toBeNull();
  });

  it("is offered on a Group hidden already, even where Agents aren't in use, so the mark can be cleared", async () => {
    vault.settings = { ...none, hiddenGroups: ["github"] };
    await openMenu("github");

    fireEvent.click(await screen.findByRole("menuitem", { name: /^Hidden from Agents/ }));

    await waitFor(() => expect(api.setGroupHiddenFromAgents).toHaveBeenCalledWith(1, "github", false));
  });
});
