import { describe, expect, it } from "vitest";

import type { AgentPairingView, AgentSettingsView, StandingApprovalView } from "@/bindings";

import { draftError } from "./StandingApprovals";
import { approvableGroups, dayIn, endOfDay, endText, groupLabel, lastDay, unattendedText, validDay } from "./standingApprovals";

const settings: AgentSettingsView = {
  agentGroup: "agents",
  agentGroupName: "Agents",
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
};

const claude: AgentPairingView = { id: "p1", name: "claude", group: "claude", scope: ["dev"], canCreate: false };

function approval(overrides: Partial<StandingApprovalView>): StandingApprovalView {
  return { group: "dev", path: "Dev", inScope: true, endsAt: null, ended: false, shells: false, ...overrides };
}

describe("a pairing's Standing approvals", () => {
  it("go only on the Groups the pairing reaches: its own subgroup and its scope, with their subgroups", () => {
    expect(approvableGroups(settings, claude).map((group) => group.path)).toEqual(["Agents/claude", "Dev", "Dev/CI"]);
    const whole = { ...claude, scope: ["root"] };
    expect(approvableGroups(settings, whole).map((group) => group.id)).toEqual(settings.groups.map((group) => group.id));
  });

  it("name the root Group the Whole Vault, and a Group the Vault no longer has as such", () => {
    expect(groupLabel("")).toBe("Whole Vault");
    expect(groupLabel("Dev/CI")).toBe("Dev/CI");
    expect(groupLabel(null)).toBe("A Group no longer in the Vault");
  });

  it("end at the end of the day the user picks, in this computer's time zone, and show that day again", () => {
    const end = endOfDay("2026-12-20");
    expect(end).toBe(new Date(2026, 11, 21).getTime() / 1000);
    expect(lastDay(end)).toBe("2026-12-20");
    // Across a month's and a year's end.
    expect(lastDay(endOfDay("2026-12-31"))).toBe("2026-12-31");
    expect(endOfDay("2026-12-31")).toBe(new Date(2027, 0, 1).getTime() / 1000);
    expect(dayIn(0, new Date(2026, 11, 16, 23, 30).getTime() / 1000)).toBe("2026-12-16");
    expect(dayIn(16, new Date(2026, 11, 16, 9).getTime() / 1000)).toBe("2027-01-01");
  });

  it("take a real day written YYYY-MM-DD, from today on, or no end date", () => {
    const now = new Date(2026, 11, 16, 15).getTime() / 1000;
    const draft = { group: "dev", existing: false, ends: true, shells: false };
    expect(validDay("2026-02-30")).toBe(false);
    expect(validDay("20/12/2026")).toBe(false);
    expect(draftError({ ...draft, day: "2026-12-16" }, now)).toBeNull();
    expect(draftError({ ...draft, day: "2026-12-15" }, now)).toBe("Choose today or a later day.");
    expect(draftError({ ...draft, day: "next week" }, now)).toBe("Write the last day it allows as YYYY-MM-DD.");
    expect(draftError({ ...draft, ends: false, day: "nonsense" }, now)).toBeNull();
  });

  it("say how long each lasts", () => {
    const end = endOfDay("2026-12-20");
    const day = new Date(2026, 11, 20).toLocaleDateString(undefined, { dateStyle: "medium" });
    expect(endText(approval({}))).toBe("No end date");
    expect(endText(approval({ endsAt: end }))).toBe(`Until the end of ${day}`);
    expect(endText(approval({ endsAt: end, ended: true }))).toBe(`Ended after ${day}`);
  });

  it("make the row say where the pairing works unattended, leaving out ended ones and those out of its scope", () => {
    expect(unattendedText([])).toBeNull();
    expect(
      unattendedText([
        approval({ path: "", group: "root" }),
        approval({ path: "Dev" }),
        approval({ path: "Dev/CI", ended: true }),
        approval({ path: "Personal", inScope: false }),
      ]),
    ).toBe("Works unattended in Whole Vault, Dev");
    expect(unattendedText([approval({ ended: true })])).toBeNull();
  });
});
