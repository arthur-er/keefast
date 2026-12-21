import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { AgentPairingView, AgentSettingsView } from "@/bindings";

vi.mock("@/api", () => ({
  errorMessage: (error: unknown) => (error instanceof Error ? error.message : String(error)),
  api: {
    createAgentPairing: vi.fn(),
    createGatewayPairing: vi.fn(),
    revokeAgentPairing: vi.fn(),
    setAgentPairingAccess: vi.fn(),
    setPairingWritesInScope: vi.fn(),
    setDefaultAgentPolicy: vi.fn(),
    renameMergedPairing: vi.fn(),
    copyText: vi.fn(),
  },
}));

const { agentsSection, gatewaysSection, PairAgentDialog, PairGatewayDialog, readsText, gatewayText, ownSubgroupHiddenText, mergedPairingText } =
  await import("./AgentSettings");
const { api } = await import("@/api");

const claude: AgentPairingView = { id: "p1", name: "claude", group: "claude", scope: ["shared"], canCreate: false, mayWriteInScope: false, needsNewSubgroup: null, needsNewName: null };

const agentes: AgentPairingView = { id: "g1", name: "agentes", group: "agentes", scope: ["shared"], canCreate: true, mayWriteInScope: false, needsNewSubgroup: null, needsNewName: null };

const settings: AgentSettingsView = {
  agentGroup: "agents",
  agentGroupName: "Agents",
  defaultAgentPolicy: "ask",
  groups: [
    { id: "root", name: "Vault", path: "", depth: 0 },
    { id: "agents", name: "Agents", path: "Agents", depth: 1 },
    { id: "claude", name: "claude", path: "Agents/claude", depth: 2 },
    { id: "shared", name: "shared", path: "Agents/shared", depth: 2 },
    { id: "agentes", name: "agentes", path: "Agents/agentes", depth: 2 },
    { id: "dev", name: "Dev", path: "Dev", depth: 1 },
    { id: "github", name: "GitHub", path: "Dev/GitHub", depth: 2 },
  ],
  pairings: [claude],
  gateways: [agentes],
  hiddenGroups: [],
};

afterEach(() => {
  cleanup();
  vi.mocked(api.createAgentPairing).mockReset();
  vi.mocked(api.createGatewayPairing).mockReset();
  vi.mocked(api.revokeAgentPairing).mockReset();
  vi.mocked(api.setAgentPairingAccess).mockReset();
  vi.mocked(api.setPairingWritesInScope).mockReset();
  vi.mocked(api.copyText).mockReset();
  vi.mocked(api.setDefaultAgentPolicy).mockReset();
  vi.mocked(api.renameMergedPairing).mockReset();
});

describe("the Default agent policy", () => {
  function showPolicy(given: AgentSettingsView) {
    const card = agentsSection(1, given, "Work")
      .cards.flat()
      .find((item) => item.id === "agentPolicy")!;
    render(<>{card.render()}</>);
  }

  it("offers ask and always deny, never always allow", () => {
    showPolicy({ ...settings, defaultAgentPolicy: "alwaysDeny" });

    const options = screen.getAllByRole("radio").map((radio) => radio.textContent);
    expect(options).toEqual(["Ask me", "Always deny"]);
    expect(screen.getByRole("radio", { name: "Always deny" }).getAttribute("aria-checked")).toBe("true");
    expect(screen.getByText(/It never allows: give a pairing a Standing approval/)).toBeTruthy();
  });

  it("sets the policy the user picks", async () => {
    vi.mocked(api.setDefaultAgentPolicy).mockResolvedValue(null);
    showPolicy(settings);

    fireEvent.click(screen.getByRole("radio", { name: "Always deny" }));

    await waitFor(() => expect(api.setDefaultAgentPolicy).toHaveBeenCalledWith(1, "alwaysDeny"));
  });
});

describe("Pair an Agent", () => {
  it("pairs the Agent with the Groups it was given, anywhere in the Vault, then shows its token once", async () => {
    vi.mocked(api.createAgentPairing).mockResolvedValue({
      pairing: { id: "p2", name: "codex", group: "codex", scope: ["shared", "github"], canCreate: false, mayWriteInScope: false, needsNewSubgroup: null, needsNewName: null },
      token: "kfa_secret-token",
    });
    const onClose = vi.fn();
    render(<PairAgentDialog vault={1} settings={settings} onClose={onClose} />);

    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "codex" } });
    fireEvent.click(screen.getByRole("checkbox", { name: "shared" }));
    fireEvent.click(screen.getByRole("checkbox", { name: "GitHub" }));
    fireEvent.click(screen.getByRole("button", { name: "Pair" }));

    const token = await screen.findByLabelText("Token");
    expect(api.createAgentPairing).toHaveBeenCalledWith(1, "codex", ["shared", "github"], false);
    expect(api.createGatewayPairing).not.toHaveBeenCalled();
    expect((token as HTMLInputElement).value).toBe("kfa_secret-token");
    expect(screen.getByText(/shows it only now/)).toBeTruthy();

    vi.mocked(api.copyText).mockResolvedValue({ clearsInSeconds: 30 });
    fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    await waitFor(() => expect(api.copyText).toHaveBeenCalledWith("kfa_secret-token", true));

    fireEvent.click(screen.getByRole("button", { name: "Done" }));
    expect(onClose).toHaveBeenCalled();
  });

  it("lets the Agent create Entries in its own subgroup when asked to", async () => {
    vi.mocked(api.createAgentPairing).mockResolvedValue({
      pairing: { id: "p2", name: "codex", group: "codex", scope: [], canCreate: true, mayWriteInScope: false, needsNewSubgroup: null, needsNewName: null },
      token: "kfa_secret-token",
    });
    render(<PairAgentDialog vault={1} settings={settings} onClose={() => {}} />);

    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "codex" } });
    fireEvent.click(screen.getByRole("checkbox", { name: "Creates Entries in its own subgroup" }));
    fireEvent.click(screen.getByRole("button", { name: "Pair" }));

    await screen.findByLabelText("Token");
    expect(api.createAgentPairing).toHaveBeenCalledWith(1, "codex", [], true);
  });

  it("shows the subgroup an Agent gets by its name as its own, already in its scope", () => {
    render(<PairAgentDialog vault={1} settings={settings} onClose={() => {}} />);

    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "claude" } });

    const own = screen.getByRole("checkbox", { name: /claude.*its own subgroup/ });
    expect(own.getAttribute("aria-checked")).toBe("true");
    expect((own as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole("checkbox", { name: "shared" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("gives the Agent the Whole Vault in one choice", async () => {
    vi.mocked(api.createAgentPairing).mockResolvedValue({
      pairing: { id: "p2", name: "codex", group: "codex", scope: ["root"], canCreate: false, mayWriteInScope: false, needsNewSubgroup: null, needsNewName: null },
      token: "kfa_secret-token",
    });
    render(<PairAgentDialog vault={1} settings={settings} onClose={() => {}} />);

    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "codex" } });
    fireEvent.click(screen.getByRole("checkbox", { name: "shared" }));
    fireEvent.click(screen.getByRole("checkbox", { name: "Whole Vault" }));

    const github = screen.getByRole("checkbox", { name: "GitHub" }) as HTMLButtonElement;
    expect(github.getAttribute("aria-checked")).toBe("true");
    expect(github.disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Pair" }));

    await screen.findByLabelText("Token");
    expect(api.createAgentPairing).toHaveBeenCalledWith(1, "codex", ["shared", "root"], false);
  });

  it("says why a pairing was refused, and shows no token", async () => {
    vi.mocked(api.createAgentPairing).mockRejectedValue(new Error("This Vault already has a pairing with this name."));
    render(<PairAgentDialog vault={1} settings={settings} onClose={() => {}} />);

    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "claude" } });
    fireEvent.click(screen.getByRole("button", { name: "Pair" }));

    await waitFor(() => expect(screen.getByText("This Vault already has a pairing with this name.")).toBeTruthy());
    expect(screen.queryByLabelText("Token")).toBeNull();
  });
});

describe("an Agent pairing's row", () => {
  it("says which Groups it reaches by path, its own subgroup first, and whether it creates Entries", () => {
    expect(readsText(claude, settings)).toBe("Reaches Agents/claude, Agents/shared");
    expect(readsText({ ...claude, scope: [] }, settings)).toBe("Reaches Agents/claude");
    expect(readsText({ ...claude, scope: ["github"], canCreate: true, mayWriteInScope: false, needsNewSubgroup: null, needsNewName: null }, settings)).toBe("Reaches Agents/claude, Dev/GitHub · creates Entries");
    expect(readsText({ ...claude, scope: ["root"] }, settings)).toBe("Reaches the Whole Vault");
  });

  it("says when it may write in its scope, and only while it may write at all", () => {
    expect(readsText({ ...claude, canCreate: true, mayWriteInScope: true }, settings)).toBe(
      "Reaches Agents/claude, Agents/shared · writes in its scope",
    );
    expect(readsText({ ...claude, canCreate: false, mayWriteInScope: true }, settings)).toBe("Reaches Agents/claude, Agents/shared");
  });

  function openAccess(pairing: AgentPairingView) {
    vi.mocked(api.setPairingWritesInScope).mockResolvedValue(null);
    const card = agentsSection(1, { ...settings, pairings: [pairing] }, "Work")
      .cards.flat()
      .filter((item) => item.id !== "agentPolicy");
    render(
      <QueryClientProvider client={new QueryClient()}>
        {card.map((item) => (
          <div key={item.id}>{item.render()}</div>
        ))}
      </QueryClientProvider>,
    );
    fireEvent.click(screen.getByRole("button", { name: "Access…" }));
  }

  it("turns on may write in its scope from its Access popover, off by default", async () => {
    openAccess({ ...claude, canCreate: true, mayWriteInScope: false, needsNewSubgroup: null, needsNewName: null });

    const check = await screen.findByRole("checkbox", { name: "May write in its scope" });
    expect(check.getAttribute("aria-checked")).toBe("false");
    expect(screen.getByText(/Each such write asks you unless a Standing approval covers its Group/)).toBeTruthy();
    fireEvent.click(check);

    await waitFor(() => expect(api.setPairingWritesInScope).toHaveBeenCalledWith(1, "p1", true));
  });

  it("can't turn on may write in its scope while it doesn't create Entries", async () => {
    openAccess({ ...claude, canCreate: false, mayWriteInScope: true });

    const check = await screen.findByRole("checkbox", { name: "May write in its scope" });
    expect(check.getAttribute("aria-checked")).toBe("false");
    expect((check as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText("Turn on writing in its own subgroup first.")).toBeTruthy();
    fireEvent.click(check);
    expect(api.setPairingWritesInScope).not.toHaveBeenCalled();
  });
});

describe("Pair a Gateway", () => {
  it("pairs the Gateway with the Groups it was given and whether it writes, then shows its token once", async () => {
    vi.mocked(api.createGatewayPairing).mockResolvedValue({
      pairing: { id: "g2", name: "chat", group: "chat", scope: ["dev"], canCreate: true, mayWriteInScope: false, needsNewSubgroup: null, needsNewName: null },
      token: "kfa_gateway-token",
    });
    const onClose = vi.fn();
    render(<PairGatewayDialog vault={1} settings={settings} onClose={onClose} />);

    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "chat" } });
    fireEvent.click(screen.getByRole("checkbox", { name: "GitHub" }));
    // Giving Dev covers GitHub, inside it, which no longer needs giving on its own.
    fireEvent.click(screen.getByRole("checkbox", { name: "Dev" }));
    fireEvent.click(screen.getByRole("checkbox", { name: "Creates and changes logins in its own subgroup" }));
    fireEvent.click(screen.getByRole("button", { name: "Pair" }));

    const token = await screen.findByLabelText("Token");
    expect(api.createGatewayPairing).toHaveBeenCalledWith(1, "chat", ["dev"], true);
    expect(api.createAgentPairing).not.toHaveBeenCalled();
    expect((token as HTMLInputElement).value).toBe("kfa_gateway-token");
    expect(screen.getByText(/shows it only now/)).toBeTruthy();
    expect(screen.getByText(/gateway\/v1/)).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Done" }));
    expect(onClose).toHaveBeenCalled();
  });

  it("is read-only unless asked to write", async () => {
    vi.mocked(api.createGatewayPairing).mockResolvedValue({
      pairing: { id: "g2", name: "chat", group: "chat", scope: [], canCreate: false, mayWriteInScope: false, needsNewSubgroup: null, needsNewName: null },
      token: "kfa_gateway-token",
    });
    render(<PairGatewayDialog vault={1} settings={settings} onClose={() => {}} />);

    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "chat" } });
    fireEvent.click(screen.getByRole("button", { name: "Pair" }));

    await screen.findByLabelText("Token");
    expect(api.createGatewayPairing).toHaveBeenCalledWith(1, "chat", [], false);
  });

  it("says why a pairing was refused, and shows no token", async () => {
    vi.mocked(api.createGatewayPairing).mockRejectedValue(new Error("This Vault already has a pairing with this name."));
    render(<PairGatewayDialog vault={1} settings={settings} onClose={() => {}} />);

    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "agentes" } });
    fireEvent.click(screen.getByRole("button", { name: "Pair" }));

    await waitFor(() => expect(screen.getByText("This Vault already has a pairing with this name.")).toBeTruthy());
    expect(screen.queryByLabelText("Token")).toBeNull();
  });
});

describe("the Gateways section", () => {
  function showSection(given: AgentSettingsView) {
    const section = gatewaysSection(1, given);
    render(<>{section.cards.flat().map((item) => <div key={item.id}>{item.render()}</div>)}</>);
    return section;
  }

  it("lists Gateway pairings apart from Agents, with what they read and whether they write", () => {
    const section = showSection(settings);

    expect(section.count).toBe(1);
    expect(screen.getByText("agentes")).toBeTruthy();
    expect(screen.getByText("Reaches Agents/agentes, Agents/shared · writes logins")).toBeTruthy();
    expect(screen.queryByText("claude")).toBeNull();
  });

  it("says when no Gateway is paired", () => {
    showSection({ ...settings, gateways: [] });

    expect(screen.getByText(/No Gateway is paired/)).toBeTruthy();
  });

  it("revokes a Gateway once confirmed", async () => {
    vi.mocked(api.revokeAgentPairing).mockResolvedValue(null);
    showSection(settings);

    fireEvent.click(screen.getByRole("button", { name: "Revoke" }));
    expect(await screen.findByText("Revoke the Gateway “agentes”?")).toBeTruthy();
    fireEvent.click(screen.getAllByRole("button", { name: "Revoke" }).at(-1)!);

    await waitFor(() => expect(api.revokeAgentPairing).toHaveBeenCalledWith(1, "g1"));
  });
});

describe("a Gateway pairing's row", () => {
  it("says which Groups it reaches, its own subgroup first, and whether it writes", () => {
    expect(gatewayText(agentes, settings)).toBe("Reaches Agents/agentes, Agents/shared · writes logins");
    expect(gatewayText({ ...agentes, canCreate: false, scope: [] }, settings)).toBe("Reaches Agents/agentes · read only");
    expect(gatewayText({ ...agentes, scope: ["root"] }, settings)).toBe("Reaches the Whole Vault · writes logins");
    expect(gatewayText({ ...agentes, mayWriteInScope: true }, settings)).toBe("Reaches Agents/agentes, Agents/shared · writes logins in its scope");
    expect(gatewayText({ ...agentes, canCreate: false, mayWriteInScope: true }, settings)).toBe("Reaches Agents/agentes, Agents/shared · read only");
  });

  it("turns off may write in its scope from its Access popover", async () => {
    vi.mocked(api.setPairingWritesInScope).mockResolvedValue(null);
    const section = gatewaysSection(1, { ...settings, gateways: [{ ...agentes, mayWriteInScope: true }] });
    render(<>{section.cards.flat().map((item) => <div key={item.id}>{item.render()}</div>)}</>);

    fireEvent.click(screen.getByRole("button", { name: "Access…" }));
    const check = await screen.findByRole("checkbox", { name: "May write in its scope" });
    expect(check.getAttribute("aria-checked")).toBe("true");
    fireEvent.click(check);

    await waitFor(() => expect(api.setPairingWritesInScope).toHaveBeenCalledWith(1, "g1", false));
  });

  it("gives a paired Gateway the Whole Vault from its Access popover", async () => {
    vi.mocked(api.setAgentPairingAccess).mockResolvedValue(null);
    const section = gatewaysSection(1, settings);
    render(<>{section.cards.flat().map((item) => <div key={item.id}>{item.render()}</div>)}</>);

    fireEvent.click(screen.getByRole("button", { name: "Access…" }));
    fireEvent.click(await screen.findByRole("checkbox", { name: "Whole Vault" }));

    await waitFor(() => expect(api.setAgentPairingAccess).toHaveBeenCalledWith(1, "g1", ["shared", "root"], true));
  });

  it("gives a Gateway back the Groups it had when the Whole Vault is unticked", async () => {
    vi.mocked(api.setAgentPairingAccess).mockResolvedValue(null);
    const whole = { ...agentes, scope: ["shared", "github", "root"] };
    const section = gatewaysSection(1, { ...settings, gateways: [whole] });
    render(<>{section.cards.flat().map((item) => <div key={item.id}>{item.render()}</div>)}</>);

    fireEvent.click(screen.getByRole("button", { name: "Access…" }));
    fireEvent.click(await screen.findByRole("checkbox", { name: "Whole Vault" }));

    await waitFor(() => expect(api.setAgentPairingAccess).toHaveBeenCalledWith(1, "g1", ["shared", "github"], true));
  });
});

describe("a Group Hidden from Agents in a pairing's Access popover", () => {
  function openAccess(scope: string[]) {
    vi.mocked(api.setAgentPairingAccess).mockResolvedValue(null);
    const hidden = { ...settings, gateways: [{ ...agentes, scope }], hiddenGroups: ["github"] };
    const section = gatewaysSection(1, hidden);
    render(<>{section.cards.flat().map((item) => <div key={item.id}>{item.render()}</div>)}</>);
    fireEvent.click(screen.getByRole("button", { name: "Access…" }));
  }

  it("shows one the scope holds ticked and labelled, and takes it out when unticked", async () => {
    openAccess(["shared", "github"]);
    const github = await screen.findByRole("checkbox", { name: /^GitHub/ });

    expect(github.getAttribute("aria-checked")).toBe("true");
    expect((github as HTMLButtonElement).disabled).toBe(false);
    expect(screen.getByText("· Hidden from Agents")).toBeTruthy();
    fireEvent.click(github);

    await waitFor(() => expect(api.setAgentPairingAccess).toHaveBeenCalledWith(1, "g1", ["shared"], true));
  });

  it("leaves one the scope doesn't hold unticked, and it can't be given", async () => {
    openAccess(["shared"]);
    const github = await screen.findByRole("checkbox", { name: /^GitHub/ });

    expect(github.getAttribute("aria-checked")).toBe("false");
    expect((github as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText("· Hidden from Agents")).toBeTruthy();
  });
});

describe("a pairing whose own subgroup is Hidden from Agents", () => {
  it("says on an Agent's row that it reads and creates nothing there, marked or below a Group marked", () => {
    const line = "Its own subgroup is Hidden from Agents, so it reads and creates nothing there";

    expect(ownSubgroupHiddenText(claude, { ...settings, hiddenGroups: ["claude"] }, "agent")).toBe(line);
    expect(ownSubgroupHiddenText(claude, { ...settings, hiddenGroups: ["agents"] }, "agent")).toBe(line);
    expect(ownSubgroupHiddenText(claude, { ...settings, hiddenGroups: ["dev"] }, "agent")).toBeNull();
    expect(ownSubgroupHiddenText(claude, settings, "agent")).toBeNull();
  });

  it("says so on a Gateway's row, and nothing on one whose own subgroup isn't", () => {
    const line = "Its own subgroup is Hidden from Agents, so it reads and writes nothing there";
    const section = gatewaysSection(1, { ...settings, hiddenGroups: ["agentes"] });
    render(<>{section.cards.flat().map((item) => <div key={item.id}>{item.render()}</div>)}</>);

    expect(screen.getByText(line)).toBeTruthy();
    cleanup();
    const shown = gatewaysSection(1, settings);
    render(<>{shown.cards.flat().map((item) => <div key={item.id}>{item.render()}</div>)}</>);
    expect(screen.queryByText(line)).toBeNull();
  });
});

describe("a pairing a Merge left needing a new subgroup or a new name", () => {
  // Paired on another copy of the Vault into claude's subgroup before the two were merged.
  const laptop: AgentPairingView = {
    id: "p2",
    name: "laptop",
    group: "claude",
    scope: ["shared"],
    canCreate: true,
    mayWriteInScope: false,
    needsNewSubgroup: "claude",
    needsNewName: null,
  };
  // Paired as claude on another copy, in a Group of its own.
  const twin: AgentPairingView = { ...laptop, id: "p3", name: "claude", group: "agentes", needsNewSubgroup: null, needsNewName: "claude" };

  function showAgents(pairings: AgentPairingView[]) {
    const cards = agentsSection(1, { ...settings, pairings }, "Work")
      .cards.flat()
      .filter((item) => item.id !== "agentPolicy");
    render(
      <QueryClientProvider client={new QueryClient()}>
        {cards.map((item) => (
          <div key={item.id}>{item.render()}</div>
        ))}
      </QueryClientProvider>,
    );
  }

  it("says which earlier pairing keeps its subgroup or its name, and counts only a held subgroup as not its own", () => {
    expect(mergedPairingText(laptop)).toBe("Needs a new subgroup: “claude” holds its own");
    expect(mergedPairingText({ ...laptop, needsNewName: "laptop" })).toBe("Needs a new subgroup: “claude” holds its own");
    expect(mergedPairingText(twin)).toBe("Needs a new name: “claude” has it");
    expect(mergedPairingText(claude)).toBeNull();
    expect(readsText(laptop, settings)).toBe("Reaches Agents/shared · creates Entries");
    expect(readsText(twin, settings)).toBe("Reaches Agents/agentes, Agents/shared · creates Entries");
  });

  it("shows on its row, with New subgroup…, and not on the earlier pairing's", () => {
    showAgents([claude, laptop]);

    expect(screen.getByText(/Needs a new subgroup: “claude” holds its own/)).toBeTruthy();
    expect(screen.getAllByRole("button", { name: "New subgroup…" })).toHaveLength(1);
    expect(screen.queryByRole("button", { name: "New name…" })).toBeNull();
  });

  it("gives it the subgroup of the name typed", async () => {
    vi.mocked(api.renameMergedPairing).mockResolvedValue({ ...laptop, name: "laptop-2", group: "new", needsNewSubgroup: null, needsNewName: null });
    showAgents([claude, laptop]);

    fireEvent.click(screen.getByRole("button", { name: "New subgroup…" }));
    fireEvent.change(await screen.findByLabelText("New name"), { target: { value: "laptop-2" } });
    fireEvent.click(screen.getByRole("button", { name: "Give it this subgroup" }));

    await waitFor(() => expect(api.renameMergedPairing).toHaveBeenCalledWith(1, "p2", "laptop-2"));
  });

  it("renames one that needs only a new name, with New name…", async () => {
    vi.mocked(api.renameMergedPairing).mockResolvedValue({ ...twin, name: "claude-2", needsNewName: null });
    showAgents([claude, twin]);

    expect(screen.getByText(/Needs a new name: “claude” has it/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "New subgroup…" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "New name…" }));
    expect(await screen.findByText(/Its subgroup keeps its own name/)).toBeTruthy();
    fireEvent.change(await screen.findByLabelText("New name"), { target: { value: "claude-2" } });
    fireEvent.click(screen.getByRole("button", { name: "Rename" }));

    await waitFor(() => expect(api.renameMergedPairing).toHaveBeenCalledWith(1, "p3", "claude-2"));
  });

  it("says why a name was refused", async () => {
    vi.mocked(api.renameMergedPairing).mockRejectedValue(new Error("This Vault already has a pairing with this name."));
    showAgents([claude, laptop]);

    fireEvent.click(screen.getByRole("button", { name: "New subgroup…" }));
    fireEvent.change(await screen.findByLabelText("New name"), { target: { value: "claude" } });
    fireEvent.click(screen.getByRole("button", { name: "Give it this subgroup" }));

    expect(await screen.findByText("This Vault already has a pairing with this name.")).toBeTruthy();
  });

  it("shows on a Gateway's row too", () => {
    const section = gatewaysSection(1, { ...settings, gateways: [{ ...agentes, group: "claude", needsNewSubgroup: "claude" }] });
    render(<>{section.cards.flat().map((item) => <div key={item.id}>{item.render()}</div>)}</>);

    expect(screen.getByText(/Needs a new subgroup: “claude” holds its own/)).toBeTruthy();
    expect(screen.getByText("Reaches Agents/shared · writes logins")).toBeTruthy();
  });
});
