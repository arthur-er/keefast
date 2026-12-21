import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { AgentPairingView, AgentSettingsView, StandingApprovalView } from "@/bindings";

vi.mock("@/api", () => ({
  errorMessage: (error: unknown) => (error instanceof Error ? error.message : String(error)),
  api: {
    getStandingApprovals: vi.fn(),
    setStandingApproval: vi.fn(),
    removeStandingApproval: vi.fn(),
  },
}));

const { StandingApprovalsDialog, UnattendedLine } = await import("./StandingApprovals");
const { endOfDay } = await import("./standingApprovals");
const { api } = await import("@/api");

const settings: AgentSettingsView = {
  agentGroup: "agents",
  agentGroupName: "Agents",
  defaultAgentPolicy: "ask",
  groups: [
    { id: "root", name: "Vault", path: "", depth: 0 },
    { id: "agents", name: "Agents", path: "Agents", depth: 1 },
    { id: "claude", name: "claude", path: "Agents/claude", depth: 2 },
    { id: "dev", name: "Dev", path: "Dev", depth: 1 },
    { id: "ci", name: "CI", path: "Dev/CI", depth: 2 },
    { id: "personal", name: "Personal", path: "Personal", depth: 1 },
  ],
  pairings: [],
  gateways: [],
  hiddenGroups: [],
};

const claude: AgentPairingView = { id: "p1", name: "claude", group: "claude", scope: ["dev"], canCreate: false, mayWriteInScope: false, needsNewSubgroup: null, needsNewName: null };

const ON_DEV: StandingApprovalView = { group: "dev", path: "Dev", inScope: true, readable: true, endsAt: null, ended: false, shells: false };

function show(approvals: StandingApprovalView[], given: AgentSettingsView = settings) {
  vi.mocked(api.getStandingApprovals).mockResolvedValue(approvals);
  vi.mocked(api.setStandingApproval).mockResolvedValue(null);
  vi.mocked(api.removeStandingApproval).mockResolvedValue(null);
  render(
    <QueryClientProvider client={new QueryClient()}>
      <StandingApprovalsDialog vault={1} settings={given} pairing={claude} onClose={() => {}} />
    </QueryClientProvider>,
  );
}

/** The Add button, once the approvals are read. */
async function addButton() {
  const button = await screen.findByRole("button", { name: /Add a Standing approval/ });
  await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));
  return button;
}

afterEach(() => {
  cleanup();
  vi.mocked(api.getStandingApprovals).mockReset();
  vi.mocked(api.setStandingApproval).mockReset();
  vi.mocked(api.removeStandingApproval).mockReset();
});

describe("an Agent pairing's Standing approvals", () => {
  it("says when there is none, and adds one on a Group of its scope with no end date and the shells box unticked", async () => {
    show([]);

    expect(await screen.findByText(/No Standing approval/)).toBeTruthy();
    fireEvent.click(await addButton());
    expect(screen.getByRole("checkbox", { name: "also shells and interpreters" }).getAttribute("aria-checked")).toBe("false");
    expect(screen.getByRole("checkbox", { name: "Ends after a day I choose" }).getAttribute("aria-checked")).toBe("false");
    fireEvent.click(screen.getByRole("button", { name: "Add" }));

    await waitFor(() => expect(api.setStandingApproval).toHaveBeenCalledWith(1, "p1", "claude", null, false));
  });

  it("adds one with an end date at the end of the chosen day, covering shells and interpreters when ticked", async () => {
    show([]);

    fireEvent.click(await addButton());
    fireEvent.click(screen.getByRole("checkbox", { name: "Ends after a day I choose" }));
    fireEvent.change(screen.getByLabelText("Last day"), { target: { value: "2099-12-20" } });
    fireEvent.click(screen.getByRole("checkbox", { name: "also shells and interpreters" }));
    fireEvent.click(screen.getByRole("button", { name: "Add" }));

    await waitFor(() => expect(api.setStandingApproval).toHaveBeenCalledWith(1, "p1", "claude", endOfDay("2099-12-20"), true));
  });

  it("refuses an end date that has passed, and saves nothing", async () => {
    show([]);

    fireEvent.click(await addButton());
    fireEvent.click(screen.getByRole("checkbox", { name: "Ends after a day I choose" }));
    fireEvent.change(screen.getByLabelText("Last day"), { target: { value: "2020-01-01" } });
    fireEvent.click(screen.getByRole("button", { name: "Add" }));

    expect(await screen.findByText("Choose today or a later day.")).toBeTruthy();
    expect(api.setStandingApproval).not.toHaveBeenCalled();
  });

  it("lists each with its Group, end date and shells box, and changes or removes one", async () => {
    show([
      ON_DEV,
      { ...ON_DEV, group: "ci", path: "Dev/CI", endsAt: endOfDay("2099-12-20"), shells: true },
      { ...ON_DEV, group: "personal", path: "Personal", inScope: false },
    ]);

    const list = await screen.findByRole("list", { name: "Standing approvals" });
    const rows = within(list).getAllByRole("listitem").map((row) => row.textContent);
    expect(rows[0]).toContain("Dev");
    expect(rows[0]).toContain("No end date");
    expect(rows[1]).toContain("Until the end of");
    expect(rows[1]).toContain("also shells and interpreters");
    expect(rows[2]).toContain("Not in its scope");

    fireEvent.click(screen.getByRole("button", { name: "Change the Standing approval on Dev/CI" }));
    expect((screen.getByLabelText("Last day") as HTMLInputElement).value).toBe("2099-12-20");
    fireEvent.click(screen.getByRole("checkbox", { name: "also shells and interpreters" }));
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.setStandingApproval).toHaveBeenCalledWith(1, "p1", "ci", endOfDay("2099-12-20"), false));

    fireEvent.click(await screen.findByRole("button", { name: "Remove the Standing approval on Dev" }));
    await waitFor(() => expect(api.removeStandingApproval).toHaveBeenCalledWith(1, "p1", "dev"));
  });

  it("offers no Group twice: one that has an approval is changed, not added again", async () => {
    show([ON_DEV]);

    fireEvent.click(await addButton());
    fireEvent.click(screen.getByRole("button", { name: "Add" }));

    await waitFor(() => expect(api.setStandingApproval).toHaveBeenCalled());
    expect(vi.mocked(api.setStandingApproval).mock.calls[0]![2]).not.toBe("dev");
  });

  it("says what the shells box does: with it unticked, a program keefast knows as a shell or an interpreter still asks", async () => {
    show([]);

    fireEvent.click(await addButton());

    expect(screen.getByText(/With this unticked, a program keefast knows as a shell or an interpreter still asks you every time/)).toBeTruthy();
  });

  it("keeps the end one has when only its shells box changes, and says when it ends if that isn't the end of a day here", async () => {
    const end = endOfDay("2099-12-20") + 3 * 3600;
    show([{ ...ON_DEV, endsAt: end }]);

    fireEvent.click(await screen.findByRole("button", { name: "Change the Standing approval on Dev" }));
    expect(screen.getByText(/as it was set elsewhere/)).toBeTruthy();
    fireEvent.click(screen.getByRole("checkbox", { name: "also shells and interpreters" }));
    fireEvent.click(screen.getByRole("button", { name: "Save" }));

    await waitFor(() => expect(api.setStandingApproval).toHaveBeenCalledWith(1, "p1", "dev", end, true));
  });

  it("says on an ended approval's line that its Group's Entries ask whatever a Group above allows", async () => {
    show([
      { ...ON_DEV, group: "root", path: "" },
      { ...ON_DEV, group: "ci", path: "Dev/CI", endsAt: endOfDay("2020-01-01"), ended: true },
    ]);

    const list = await screen.findByRole("list", { name: "Standing approvals" });
    const rows = within(list).getAllByRole("listitem").map((row) => row.textContent ?? "");
    expect(rows[0]).not.toContain("ask");
    expect(rows[1]).toContain("Ended after");
    expect(rows[1]).toContain("Its Group's Entries ask, whatever a Standing approval on a Group above allows.");
  });

  it("shows one this version can't read as such, to be removed but not changed", async () => {
    show([{ ...ON_DEV, readable: false }]);

    const list = await screen.findByRole("list", { name: "Standing approvals" });
    expect(within(list).getByRole("listitem").textContent).toContain("This version of keefast can't read it");
    expect(screen.queryByRole("button", { name: "Change the Standing approval on Dev" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Remove the Standing approval on Dev" }));

    await waitFor(() => expect(api.removeStandingApproval).toHaveBeenCalledWith(1, "p1", "dev"));
  });
});

describe("a Standing approval on a Group Hidden from Agents", () => {
  const hidden: AgentSettingsView = { ...settings, hiddenGroups: ["ci"] };
  const ON_CI: StandingApprovalView = { ...ON_DEV, group: "ci", path: "Dev/CI" };

  it("is listed as Hidden from Agents, allowing nothing while it is, and can be removed but not changed", async () => {
    show([ON_DEV, ON_CI], hidden);

    const list = await screen.findByRole("list", { name: "Standing approvals" });
    const rows = within(list).getAllByRole("listitem");
    expect(rows[0]!.textContent).not.toContain("Hidden from Agents");
    expect(rows[1]!.textContent).toContain("· Hidden from Agents");
    expect(rows[1]!.textContent).toContain("Allows nothing while it is");
    expect(screen.queryByRole("button", { name: "Change the Standing approval on Dev/CI" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Remove the Standing approval on Dev/CI" }));

    await waitFor(() => expect(api.removeStandingApproval).toHaveBeenCalledWith(1, "p1", "ci"));
  });

  it("can't be added: with every Group the pairing reaches hidden, there is nowhere to add one", async () => {
    show([], { ...settings, hiddenGroups: ["claude", "dev"] });

    const add = await screen.findByRole("button", { name: /Add a Standing approval/ });
    await waitFor(() => expect(api.getStandingApprovals).toHaveBeenCalled());
    await screen.findByText(/No Standing approval/);
    expect((add as HTMLButtonElement).disabled).toBe(true);
  });

  it("makes no pairing's row say it works unattended", async () => {
    vi.mocked(api.getStandingApprovals).mockResolvedValue([ON_CI]);
    render(
      <QueryClientProvider client={new QueryClient()}>
        <UnattendedLine vault={1} pairing="p1" hidden={new Set(["ci"])} />
        <div>rendered</div>
      </QueryClientProvider>,
    );

    await screen.findByText("rendered");
    await waitFor(() => expect(api.getStandingApprovals).toHaveBeenCalled());
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(screen.queryByText(/Works unattended/)).toBeNull();
  });
});

describe("an Agent pairing's row", () => {
  it("stops saying it works unattended once its approval's end passes, without the Vault changing", async () => {
    const end = Math.ceil(Date.now() / 1000) + 1;
    vi.mocked(api.getStandingApprovals).mockResolvedValue([{ ...ON_DEV, endsAt: end }]);
    render(
      <QueryClientProvider client={new QueryClient()}>
        <UnattendedLine vault={1} pairing="p1" />
      </QueryClientProvider>,
    );

    expect(await screen.findByText("Works unattended in Dev")).toBeTruthy();
    await waitFor(() => expect(screen.queryByText("Works unattended in Dev")).toBeNull(), { timeout: 4000 });
    expect(api.getStandingApprovals).toHaveBeenCalledTimes(1);
  });
});
