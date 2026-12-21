import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { AgentHostView, AgentSettingsView, AiToolView, ConnectedAiTool, ConnectedRemoteAiTool, WorkspaceSnapshot } from "@/bindings";

vi.mock("@/api", () => ({
  errorMessage: (error: unknown) => (error instanceof Error ? error.message : String(error)),
  api: {
    getWorkspace: vi.fn(),
    getAgentSettings: vi.fn(),
    getAiTools: vi.fn(),
    connectAiTool: vi.fn(),
    disconnectAiTool: vi.fn(),
    copyText: vi.fn(),
    getAgentHosts: vi.fn(),
    requestAiToolPairing: vi.fn(),
    finishAiToolPairing: vi.fn(),
    cancelAiToolPairing: vi.fn(),
  },
  onEvent: vi.fn(),
}));

const { AiToolRows, ConnectDialog, connectionText, reachesText, remoteReplacingText, replacingText, unattendedText } = await import("./ConnectAiTool");
const { api } = await import("@/api");

const settings: AgentSettingsView = {
  agentGroup: "agents",
  agentGroupName: "Agents",
  groups: [
    { id: "root", name: "Vault", path: "", depth: 0 },
    { id: "agents", name: "Agents", path: "Agents", depth: 1 },
    { id: "dev", name: "Dev", path: "Dev", depth: 1 },
    { id: "github", name: "GitHub", path: "Dev/GitHub", depth: 2 },
    { id: "ops", name: "Ops", path: "Ops", depth: 1 },
  ],
  pairings: [],
  gateways: [],
  defaultAgentPolicy: "ask",
  hiddenGroups: [],
};

const workspace = { vaults: [{ id: 1, name: "Work", state: "unlocked" }, { id: 2, name: "Home", state: "locked" }] } as unknown as WorkspaceSnapshot;

const tool = (view: Partial<AiToolView>): AiToolView => ({
  tool: "claudeCode",
  name: "Claude Code",
  configPath: "/home/you/.claude.json",
  shellNotGiven: null,
  connection: { kind: "none" },
  ...view,
});

const connected: ConnectedAiTool = {
  pairing: { id: "p1", name: "Claude Code", group: "cc", scope: [], canCreate: false, mayWriteInScope: false, needsNewSubgroup: null, needsNewName: null },
  configPath: "/home/you/.claude.json",
  snippet: null,
  linkTarget: null,
  backups: ["/home/you/.local/share/keefast/connect-backups/claude-code/.claude.json.20261216T120000Z"],
  shellFile: "/home/you/.claude/settings.json",
  notes: [],
};

function withQueries(children: ReactNode) {
  return render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>{children}</QueryClientProvider>);
}

/** The Connect button, once the Vault's settings are read. */
async function connectButton() {
  const button = await screen.findByRole("button", { name: "Connect" });
  await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));
  return button;
}

const buildServer: AgentHostView = {
  id: "h1",
  name: "Build server",
  url: "https://build.example:8443",
  trustsOwnCertificate: true,
  state: "connected",
  problem: null,
};

const connectedRemote: ConnectedRemoteAiTool = {
  pairingName: "Cursor",
  hostName: "Build server",
  configPath: "/home/you/.cursor/mcp.json",
  linkTarget: null,
  backups: [],
  shellFile: null,
  notes: [],
};

beforeEach(() => {
  vi.mocked(api.getWorkspace).mockResolvedValue(workspace);
  vi.mocked(api.getAgentSettings).mockResolvedValue(settings);
  vi.mocked(api.getAgentHosts).mockResolvedValue([]);
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("the Connect dialog", () => {
  it("connects with nothing ticked and Unattended off by default, then says what keefast wrote", async () => {
    vi.mocked(api.connectAiTool).mockResolvedValue(connected);
    withQueries(<ConnectDialog vault={1} tool="claudeCode" toolName="Claude Code" onClose={() => {}} />);

    fireEvent.click(await connectButton());

    expect(screen.getByRole("checkbox", { name: "Unattended" }).getAttribute("aria-checked")).toBe("false");
    await screen.findByText("Claude Code is connected");
    expect(api.connectAiTool).toHaveBeenCalledWith(1, "claudeCode", null, [], false);
    expect(screen.getByText("Paired with Work as “Claude Code”. It reaches its own subgroup only.")).toBeTruthy();
    expect(screen.getByText("/home/you/.claude.json")).toBeTruthy();
    expect(screen.getByText("/home/you/.claude/settings.json")).toBeTruthy();
    expect(screen.getByText("/home/you/.local/share/keefast/connect-backups/claude-code/.claude.json.20261216T120000Z")).toBeTruthy();
  });

  it("says what each state of Unattended does, and warns of the Whole Vault unattended", async () => {
    withQueries(<ConnectDialog vault={1} tool="codex" toolName="Codex" onClose={() => {}} />);
    await connectButton();

    expect(screen.getByText(/^Off: each use of a secret asks you first/)).toBeTruthy();
    expect(screen.queryByText(/without asking/)).toBeNull();
    fireEvent.click(screen.getByRole("checkbox", { name: "Whole Vault" }));
    expect(screen.queryByText(/without asking/)).toBeNull();
    expect(screen.queryByRole("note")).toBeNull();

    fireEvent.click(screen.getByRole("checkbox", { name: "Unattended" }));
    const warning = screen.getByRole("note");
    expect(warning.className).toContain("warn");
    expect(warning.textContent).toMatch(/^A Standing approval on the Whole Vault, with no end date/);
    expect(warning.textContent).toMatch(/Shells and interpreters still ask/);

    fireEvent.click(screen.getByRole("checkbox", { name: "Whole Vault" }));
    expect(screen.queryByRole("note")).toBeNull();
    expect(screen.getByText(/^A Standing approval on its own subgroup, with no end date/)).toBeTruthy();
  });

  it("says what Unattended off and on mean under a Default agent policy of Always deny", async () => {
    vi.mocked(api.getAgentSettings).mockResolvedValue({ ...settings, defaultAgentPolicy: "alwaysDeny" });
    withQueries(<ConnectDialog vault={1} tool="codex" toolName="Codex" onClose={() => {}} />);
    await connectButton();

    expect(screen.getByText(/^Off: this Vault's Default agent policy is Always deny, so each use of a secret is refused without asking you/)).toBeTruthy();
    expect(screen.queryByText(/asks you/)).toBeNull();
    fireEvent.click(screen.getByRole("checkbox", { name: "Unattended" }));
    expect(screen.getByText(/Shells and interpreters are still refused/)).toBeTruthy();
    expect(screen.queryByText(/still ask/)).toBeNull();
  });

  it("says before connecting which pairing its config's token belongs to, and what becomes of it", async () => {
    withQueries(
      <ConnectDialog
        vault={1}
        tool="cursor"
        toolName="Cursor"
        connection={{ kind: "elsewhere", hasToken: true, heldBy: { vault: 2, vaultName: "Home", pairing: "p9", pairingName: "Cursor", gateway: false } }}
        onClose={() => {}}
      />,
    );
    await connectButton();

    expect(screen.getByRole("note").textContent).toBe("It is connected to Home as “Cursor”: keefast revokes that pairing once the new one is written.");
  });

  it("names a link's target and each backup in the result", async () => {
    vi.mocked(api.connectAiTool).mockResolvedValue({ ...connected, linkTarget: "/home/you/dotfiles/claude.json" });
    withQueries(<ConnectDialog vault={1} tool="claudeCode" toolName="Claude Code" onClose={() => {}} />);

    fireEvent.click(await connectButton());

    expect(await screen.findByText("/home/you/dotfiles/claude.json")).toBeTruthy();
    expect(screen.getByText(/where the token now is/)).toBeTruthy();
  });

  it("connects to the Whole Vault, unattended", async () => {
    vi.mocked(api.connectAiTool).mockResolvedValue({ ...connected, pairing: { ...connected.pairing, scope: ["root"] } });
    withQueries(<ConnectDialog vault={1} tool="claudeCode" toolName="Claude Code" onClose={() => {}} />);
    const button = await connectButton();

    fireEvent.click(screen.getByRole("checkbox", { name: "Whole Vault" }));
    fireEvent.click(screen.getByRole("checkbox", { name: "Unattended" }));
    fireEvent.click(button);

    await screen.findByText("Claude Code is connected");
    expect(api.connectAiTool).toHaveBeenCalledWith(1, "claudeCode", null, ["root"], true);
  });

  it("names another tool, then shows its snippet once, to copy", async () => {
    vi.mocked(api.connectAiTool).mockResolvedValue({
      ...connected,
      pairing: { ...connected.pairing, name: "Zed" },
      configPath: null,
      shellFile: null,
      snippet: '{"mcpServers":{"keefast":{}}}',
      notes: ["Give the tool's shell KEEFAST_AGENT_TOKEN=kfa_x too."],
    });
    withQueries(<ConnectDialog vault={1} tool="other" toolName="another tool" onClose={() => {}} />);
    const button = await screen.findByRole("button", { name: "Connect" });
    await screen.findByRole("checkbox", { name: "Unattended" });
    expect((button as HTMLButtonElement).disabled).toBe(true);

    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Zed" } });
    fireEvent.click(await connectButton());

    const snippet = await screen.findByLabelText("Config");
    expect(api.connectAiTool).toHaveBeenCalledWith(1, "other", "Zed", [], false);
    expect((snippet as HTMLTextAreaElement).value).toBe('{"mcpServers":{"keefast":{}}}');
    expect(screen.getByText(/shows its token only now/)).toBeTruthy();
    vi.mocked(api.copyText).mockResolvedValue({ clearsInSeconds: 30 });
    fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    await waitFor(() => expect(api.copyText).toHaveBeenCalledWith('{"mcpServers":{"keefast":{}}}', true));
  });

  it("asks for the Agent group first when the Vault has none", async () => {
    vi.mocked(api.getAgentSettings).mockResolvedValue({ ...settings, agentGroup: null, agentGroupName: null });
    withQueries(<ConnectDialog vault={1} tool="cursor" toolName="Cursor" onClose={() => {}} />);

    expect(await screen.findByText("Choose the Agent group of Work first, in its settings.")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Connect" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("says why Connect was refused, and stays open", async () => {
    vi.mocked(api.connectAiTool).mockRejectedValue(new Error("/home/you/.codex/config.toml can't be read: keefast changed nothing."));
    withQueries(<ConnectDialog vault={1} tool="codex" toolName="Codex" onClose={() => {}} />);

    fireEvent.click(await connectButton());

    expect(await screen.findByText("/home/you/.codex/config.toml can't be read: keefast changed nothing.")).toBeTruthy();
    expect(screen.queryByText("Codex is connected")).toBeNull();
  });
});

describe("connecting a tool to an Agent host", () => {
  it("offers no choice of host when this desktop is an Approver for none", async () => {
    withQueries(<ConnectDialog vault={1} tool="cursor" toolName="Cursor" onClose={() => {}} />);
    await connectButton();

    expect(screen.queryByRole("radiogroup", { name: "Connect to" })).toBeNull();
  });

  it("offers no Agent host to a tool that can't reach one, nor to another tool", async () => {
    vi.mocked(api.getAgentHosts).mockResolvedValue([buildServer]);
    withQueries(<ConnectDialog vault={1} tool="claudeDesktop" toolName="Claude Desktop" onClose={() => {}} />);
    await connectButton();

    expect(screen.queryByRole("radiogroup", { name: "Connect to" })).toBeNull();
  });

  it("asks the host, shows the code to type on another Approver, and says what keefast wrote once approved", async () => {
    vi.mocked(api.getAgentHosts).mockResolvedValue([buildServer]);
    vi.mocked(api.requestAiToolPairing).mockResolvedValue({ request: "r1", hostName: "Build server", code: "ABCD-EFGH", secondsLeft: 60 });
    let approve: (connected: ConnectedRemoteAiTool) => void = () => {};
    vi.mocked(api.finishAiToolPairing).mockReturnValue(new Promise((resolve) => (approve = resolve)));
    withQueries(<ConnectDialog vault={1} tool="cursor" toolName="Cursor" onClose={() => {}} />);

    fireEvent.click(await screen.findByRole("radio", { name: "Build server" }));
    expect(screen.queryByRole("checkbox", { name: "Unattended" })).toBeNull();
    expect(screen.queryByRole("combobox", { name: "Vault" })).toBeNull();
    fireEvent.click(await connectButton());

    expect(await screen.findByText("ABCD-EFGH")).toBeTruthy();
    expect(api.requestAiToolPairing).toHaveBeenCalledWith("h1", "cursor", "");
    expect(api.finishAiToolPairing).toHaveBeenCalledWith("r1");
    expect(screen.getByText(/Approve it here, with nothing to type, or type this code into another Approver of Build server/)).toBeTruthy();

    approve(connectedRemote);
    await screen.findByText("Cursor is connected");
    expect(screen.getByText("Paired with Build server as “Cursor”.")).toBeTruthy();
    expect(screen.getByText("/home/you/.cursor/mcp.json")).toBeTruthy();
  });

  it("says when the request was denied, and writes nothing", async () => {
    vi.mocked(api.getAgentHosts).mockResolvedValue([buildServer]);
    vi.mocked(api.requestAiToolPairing).mockResolvedValue({ request: "r1", hostName: "Build server", code: "ABCD-EFGH", secondsLeft: 60 });
    vi.mocked(api.finishAiToolPairing).mockRejectedValue(new Error("The pairing request was denied on the Approver, or its code was typed wrong too many times. Nothing was written."));
    withQueries(<ConnectDialog vault={1} tool="cursor" toolName="Cursor" onClose={() => {}} />);

    fireEvent.click(await screen.findByRole("radio", { name: "Build server" }));
    fireEvent.click(await connectButton());

    expect(await screen.findByText("The pairing request was denied on the Approver, or its code was typed wrong too many times. Nothing was written.")).toBeTruthy();
    expect(screen.queryByText("Cursor is connected")).toBeNull();
  });

  it("counts down to when the request expires while it waits", async () => {
    vi.mocked(api.getAgentHosts).mockResolvedValue([buildServer]);
    vi.mocked(api.requestAiToolPairing).mockResolvedValue({ request: "r1", hostName: "Build server", code: "ABCD-EFGH", secondsLeft: 60 });
    vi.mocked(api.finishAiToolPairing).mockReturnValue(new Promise(() => {}));
    withQueries(<ConnectDialog vault={1} tool="cursor" toolName="Cursor" onClose={() => {}} />);
    fireEvent.click(await screen.findByRole("radio", { name: "Build server" }));
    fireEvent.click(await connectButton());
    expect(await screen.findByText(/the request expires in 1:00/)).toBeTruthy();

    // Five seconds later, by the clock: the countdown follows it.
    vi.useFakeTimers({ toFake: ["Date"] });
    try {
      vi.setSystemTime(Date.now() + 5_000);
      expect(await screen.findByText(/the request expires in 0:55/)).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });

  it("says what connecting does to the keefast server the config holds, with a host chosen too", async () => {
    vi.mocked(api.getAgentHosts).mockResolvedValue([buildServer]);
    withQueries(
      <ConnectDialog vault={1} tool="cursor" toolName="Cursor" connection={{ kind: "here", pairing: "p1", pairingName: "Cursor" }} onClose={() => {}} />,
    );

    fireEvent.click(await screen.findByRole("radio", { name: "Build server" }));

    expect(await screen.findByText("It is connected to Work as “Cursor”: keefast revokes that pairing once Build server makes the new one.")).toBeTruthy();
  });

  it("keeps working when the tool changes to one that can reach a host", async () => {
    vi.mocked(api.getAgentHosts).mockResolvedValue([buildServer]);
    const view = withQueries(<ConnectDialog vault={1} tool="claudeDesktop" toolName="Claude Desktop" onClose={() => {}} />);
    await connectButton();

    view.rerender(
      <QueryClientProvider client={new QueryClient()}>
        <ConnectDialog vault={1} tool="cursor" toolName="Cursor" onClose={() => {}} />
      </QueryClientProvider>,
    );

    expect(await screen.findByRole("radio", { name: "Build server" })).toBeTruthy();
  });

  it("gives up on the request when closed while it waits", async () => {
    vi.mocked(api.getAgentHosts).mockResolvedValue([buildServer]);
    vi.mocked(api.requestAiToolPairing).mockResolvedValue({ request: "r1", hostName: "Build server", code: "ABCD-EFGH", secondsLeft: 60 });
    vi.mocked(api.finishAiToolPairing).mockReturnValue(new Promise(() => {}));
    vi.mocked(api.cancelAiToolPairing).mockResolvedValue(null);
    const onClose = vi.fn();
    withQueries(<ConnectDialog vault={1} tool="cursor" toolName="Cursor" onClose={onClose} />);

    fireEvent.click(await screen.findByRole("radio", { name: "Build server" }));
    fireEvent.click(await connectButton());
    await screen.findByText("ABCD-EFGH");
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));

    expect(api.cancelAiToolPairing).toHaveBeenCalledWith("r1");
    expect(onClose).toHaveBeenCalled();
  });
});

describe("the AI tools rows", () => {
  it("say how each tool's config stands", () => {
    expect(connectionText(tool({}))).toBe("Not connected · /home/you/.claude.json");
    expect(connectionText(tool({ connection: { kind: "here", pairing: "p1", pairingName: "Claude Code 2" } }))).toBe(
      "Connected as “Claude Code 2” · /home/you/.claude.json",
    );
    const held = { vault: 2, vaultName: "Home", pairing: "p9", pairingName: "Cursor", gateway: false };
    expect(connectionText(tool({ connection: { kind: "elsewhere", hasToken: true, heldBy: held } }))).toBe("Connected to Home as “Cursor” · /home/you/.claude.json");
    expect(connectionText(tool({ connection: { kind: "elsewhere", hasToken: true, heldBy: { ...held, gateway: true, pairingName: "agentes" } } }))).toMatch(
      /^Its keefast server holds the Gateway pairing “agentes”'s token/,
    );
    expect(connectionText(tool({ connection: { kind: "elsewhere", hasToken: true, heldBy: null } }))).toMatch(/^Its keefast server's token is no unlocked Vault's/);
    expect(connectionText(tool({ connection: { kind: "elsewhere", hasToken: false, heldBy: null } }))).toMatch(/^Its keefast server has no token/);
    expect(connectionText(tool({ connection: { kind: "unreadable", message: "It can't be read." } }))).toBe("It can't be read.");
  });

  it("disconnect a connected tool once confirmed, and can't connect one whose config can't be read", async () => {
    vi.mocked(api.getAiTools).mockResolvedValue([
      tool({ tool: "cursor", name: "Cursor", configPath: "/home/you/.cursor/mcp.json", connection: { kind: "here", pairing: "p1", pairingName: "Cursor" } }),
      tool({ tool: "geminiCli", name: "Gemini CLI", connection: { kind: "unreadable", message: "It can't be read." } }),
    ]);
    vi.mocked(api.disconnectAiTool).mockResolvedValue({ left: [] });
    withQueries(<AiToolRows vault={1} />);

    fireEvent.click(await screen.findByRole("button", { name: "Disconnect" }));
    expect(await screen.findByText("Disconnect Cursor?")).toBeTruthy();
    fireEvent.click(screen.getAllByRole("button", { name: "Disconnect" }).at(-1)!);
    await waitFor(() => expect(api.disconnectAiTool).toHaveBeenCalledWith(1, "cursor", "p1"));

    const [gemini, another] = screen.getAllByRole("button", { name: "Connect…" });
    expect((gemini as HTMLButtonElement).disabled).toBe(true);
    expect((another as HTMLButtonElement).disabled).toBe(false);
  });
});

describe("Unattended's Standing approvals", () => {
  it("go on its own subgroup, each chosen Group, or the Whole Vault", () => {
    expect(unattendedText(settings, [])).toBe("A Standing approval on its own subgroup");
    expect(unattendedText(settings, ["dev", "ops"])).toBe("A Standing approval on its own subgroup and on Dev, Ops");
    expect(unattendedText(settings, ["dev", "root"])).toBe("A Standing approval on the Whole Vault");
    // As the backend gives them: the outer of two Groups one inside the other, none hidden.
    expect(unattendedText(settings, ["github", "dev"])).toBe("A Standing approval on its own subgroup and on Dev");
    expect(unattendedText({ ...settings, hiddenGroups: ["ops"] }, ["dev", "ops"])).toBe("A Standing approval on its own subgroup and on Dev");
    // Its own subgroup is in the Agent group: inside a chosen Agents, or hidden with it.
    expect(unattendedText(settings, ["agents", "dev"])).toBe("A Standing approval on Agents, Dev");
    expect(unattendedText({ ...settings, hiddenGroups: ["agents"] }, ["dev"])).toBe("A Standing approval on Dev");
    expect(unattendedText({ ...settings, hiddenGroups: ["agents"] }, [])).toBe("No Standing approval, as its own subgroup is Hidden from Agents");
  });

  it("match what the tool reaches", () => {
    expect(reachesText(settings, [])).toBe("It reaches its own subgroup only.");
    expect(reachesText(settings, ["github"])).toBe("It reaches its own subgroup and Dev/GitHub.");
    expect(reachesText(settings, ["root"])).toBe("It reaches the Whole Vault.");
  });
});

describe("what Connect says of the keefast server a config holds", () => {
  const held = { vault: 2, vaultName: "Home", pairing: "p9", pairingName: "Codex", gateway: false };
  it("names the pairing it revokes, or keeps", () => {
    expect(replacingText({ kind: "none" }, 1, "Work", 1)).toBeNull();
    expect(replacingText({ kind: "here", pairing: "p1", pairingName: "Codex" }, 1, "Work", 1)).toMatch(/^It is connected to this Vault already, as “Codex”: that pairing keeps its token/);
    expect(replacingText({ kind: "here", pairing: "p1", pairingName: "Codex" }, 1, "Work", 2)).toBe(
      "It is connected to Work as “Codex”: keefast revokes that pairing once the new one is written.",
    );
    expect(replacingText({ kind: "elsewhere", hasToken: true, heldBy: held }, 1, "Work", 2)).toMatch(/^It is connected to this Vault already/);
  });

  it("leaves a Gateway paired, and says what it replaces when it can't name a pairing", () => {
    expect(replacingText({ kind: "elsewhere", hasToken: true, heldBy: { ...held, gateway: true, pairingName: "agentes" } }, 1, "Work", 1)).toBe(
      "Its config holds the token of the Gateway pairing “agentes” of Home: keefast replaces it in the config, and leaves the Gateway paired.",
    );
    expect(replacingText({ kind: "elsewhere", hasToken: true, heldBy: null }, 1, "Work", 1)).toMatch(/whose token is no unlocked Vault's: keefast replaces it/);
    expect(replacingText({ kind: "elsewhere", hasToken: false, heldBy: null }, 1, "Work", 1)).toMatch(/no token, as one written by hand: keefast replaces it/);
  });

  it("says the same with an Agent host chosen, and that a pairing of the host itself stays", () => {
    expect(remoteReplacingText({ kind: "none" }, 1, "Work", "Build server")).toBeNull();
    expect(remoteReplacingText({ kind: "here", pairing: "p1", pairingName: "Codex" }, 1, "Work", "Build server")).toBe(
      "It is connected to Work as “Codex”: keefast revokes that pairing once Build server makes the new one.",
    );
    expect(remoteReplacingText({ kind: "elsewhere", hasToken: true, heldBy: { ...held, gateway: true, pairingName: "agentes" } }, 1, "Work", "Build server")).toMatch(
      /Gateway pairing “agentes” of Home: keefast replaces it in the config, and leaves the Gateway paired/,
    );
    expect(remoteReplacingText({ kind: "elsewhere", hasToken: true, heldBy: null }, 1, "Work", "Build server")).toMatch(
      /If it is a pairing of Build server, that pairing stays, its token only in the config's backup/,
    );
    expect(remoteReplacingText({ kind: "elsewhere", hasToken: false, heldBy: null }, 1, "Work", "Build server")).toMatch(/no token/);
  });
});
