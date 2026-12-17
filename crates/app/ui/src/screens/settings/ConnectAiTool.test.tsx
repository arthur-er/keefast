import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { AgentSettingsView, AiToolView, ConnectedAiTool, WorkspaceSnapshot } from "@/bindings";

vi.mock("@/api", () => ({
  errorMessage: (error: unknown) => (error instanceof Error ? error.message : String(error)),
  api: {
    getWorkspace: vi.fn(),
    getAgentSettings: vi.fn(),
    getAiTools: vi.fn(),
    connectAiTool: vi.fn(),
    disconnectAiTool: vi.fn(),
    copyText: vi.fn(),
  },
  onEvent: vi.fn(),
}));

const { AiToolRows, ConnectDialog, connectionText, reachesText, unattendedText } = await import("./ConnectAiTool");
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
  pairing: { id: "p1", name: "Claude Code", group: "cc", scope: [], canCreate: false },
  configPath: "/home/you/.claude.json",
  snippet: null,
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

beforeEach(() => {
  vi.mocked(api.getWorkspace).mockResolvedValue(workspace);
  vi.mocked(api.getAgentSettings).mockResolvedValue(settings);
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
  });

  it("says the shells box isn't in the dialog, and where Unattended puts the Standing approval", async () => {
    withQueries(<ConnectDialog vault={1} tool="codex" toolName="Codex" onClose={() => {}} />);
    await connectButton();

    expect(screen.getByText(/Shells and interpreters still ask/)).toBeTruthy();
    fireEvent.click(screen.getByRole("checkbox", { name: "Unattended" }));
    expect(screen.getByText(/A Standing approval on its own subgroup, with no end date/)).toBeTruthy();
    fireEvent.click(screen.getByRole("checkbox", { name: "Whole Vault" }));
    expect(screen.getByText(/A Standing approval on the Whole Vault, with no end date/)).toBeTruthy();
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

describe("the AI tools rows", () => {
  it("say how each tool's config stands", () => {
    expect(connectionText(tool({}))).toBe("Not connected · /home/you/.claude.json");
    expect(connectionText(tool({ connection: { kind: "here", pairing: "p1", pairingName: "Claude Code 2" } }))).toBe(
      "Connected as “Claude Code 2” · /home/you/.claude.json",
    );
    expect(connectionText(tool({ connection: { kind: "elsewhere" } }))).toMatch(/^Its config reaches another Vault/);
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
    expect(unattendedText(settings, ["dev", "ops"])).toBe("A Standing approval on Dev, Ops");
    expect(unattendedText(settings, ["dev", "root"])).toBe("A Standing approval on the Whole Vault");
  });

  it("match what the tool reaches", () => {
    expect(reachesText(settings, [])).toBe("It reaches its own subgroup only.");
    expect(reachesText(settings, ["github"])).toBe("It reaches its own subgroup and Dev/GitHub.");
    expect(reachesText(settings, ["root"])).toBe("It reaches the Whole Vault.");
  });
});
