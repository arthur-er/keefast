import { describe, expect, it } from "vitest";

import type { AgentPairingView, AgentSettingsView, StandingApprovalView } from "@/bindings";

import {
  LATEST_END, approvableGroups, dayIn, draftEnd, draftError, editDraft, endOfDay, endText, groupLabel, lastDay, unattendedText, validDay,
} from "./standingApprovals";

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

function approval(overrides: Partial<StandingApprovalView>): StandingApprovalView {
  return { group: "dev", path: "Dev", inScope: true, readable: true, endsAt: null, ended: false, shells: false, ...overrides };
}

/** Runs `run` with this computer's time zone set to `zone`. */
function inZone<T>(zone: string, run: () => T): T {
  const was = process.env.TZ;
  process.env.TZ = zone;
  try {
    return run();
  } finally {
    if (was === undefined) delete process.env.TZ;
    else process.env.TZ = was;
  }
}

describe("a pairing's Standing approvals", () => {
  it("go only on the Groups the pairing reaches: its own subgroup and its scope, with their subgroups", () => {
    expect(approvableGroups(settings, claude).map((group) => group.path)).toEqual(["Agents/claude", "Dev", "Dev/CI"]);
    const whole = { ...claude, scope: ["root"] };
    expect(approvableGroups(settings, whole).map((group) => group.id)).toEqual(settings.groups.map((group) => group.id));
  });

  it("never go on a Group Hidden from Agents, or one below it, as the scope picker never shows one as reached", () => {
    const hidden = { ...settings, hiddenGroups: ["dev"] };
    expect(approvableGroups(hidden, claude).map((group) => group.path)).toEqual(["Agents/claude"]);
    const whole = { ...claude, scope: ["root"] };
    expect(approvableGroups(hidden, whole).map((group) => group.path)).toEqual(["", "Agents", "Agents/claude", "Personal"]);
  });

  it("never go on the Group a pairing that needs a new subgroup was made with, nor one below it", () => {
    const withSub = { ...settings, groups: [...settings.groups.slice(0, 3), { id: "sub", name: "sub", path: "Agents/claude/sub", depth: 3 }, ...settings.groups.slice(3)] };
    const laptop = { ...claude, name: "laptop", scope: ["agents"], needsNewSubgroup: "claude" };
    expect(approvableGroups(withSub, laptop).map((group) => group.path)).toEqual(["Agents"]);
    const whole = { ...laptop, scope: ["root"] };
    expect(approvableGroups(withSub, whole).map((group) => group.path)).toEqual(["", "Agents", "Dev", "Dev/CI", "Personal"]);
    expect(approvableGroups(withSub, { ...laptop, needsNewSubgroup: null }).map((group) => group.path)).toEqual(["Agents", "Agents/claude", "Agents/claude/sub"]);
  });

  it("on a Group Hidden from Agents allow nothing, so the row never says the pairing works unattended there", () => {
    const hidden = new Set(["ci"]);
    const now = Date.now() / 1000;
    expect(unattendedText([approval({ group: "ci", path: "Dev/CI" })], now, hidden)).toBeNull();
    expect(unattendedText([approval({}), approval({ group: "ci", path: "Dev/CI" })], now, hidden)).toBe("Works unattended in Dev");
    expect(unattendedText([approval({ group: "ci", path: "Dev/CI" })], now)).toBe("Works unattended in Dev/CI");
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
    const draft = { group: "dev", existing: false, ends: true, shells: false, endsAt: null };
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
    const before = end - 60;
    expect(endText(approval({}), before)).toBe("No end date");
    expect(endText(approval({ endsAt: end }), before)).toBe(`Until the end of ${day}`);
    expect(endText(approval({ endsAt: end, ended: true }), before)).toBe(`Ended after ${day}`);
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
    ).toBe("Works unattended in Whole Vault, Dev, except Dev/CI");
    expect(unattendedText([approval({ ended: true })])).toBeNull();
  });

  it("keep the end one has when it is changed without picking another day, and show it as a moment in another time zone", () => {
    const end = inZone("America/Sao_Paulo", () => endOfDay("2026-12-31"));
    expect(end).toBe(Date.parse("2027-01-01T03:00:00Z") / 1000);
    expect(inZone("America/Sao_Paulo", () => endText(approval({ endsAt: end }), end - 60))).toMatch(/^Until the end of Dec 31, 2026$/);

    inZone("Europe/Berlin", () => {
      const draft = { ...editDraft(approval({ endsAt: end })), shells: true };
      expect(draft.day).toBe("2027-01-01");
      expect(draftError(draft, end - 60)).toBeNull();
      expect(draftEnd(draft)).toBe(end);
      // Picking another day ends it at the end of that day here.
      expect(draftEnd({ ...draft, day: "2027-01-02" })).toBe(new Date(2027, 0, 3).getTime() / 1000);
      const moment = new Date(end * 1000).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
      expect(moment).toContain("4:00");
      expect(endText(approval({ endsAt: end }), end - 60)).toBe(`Until ${moment}`);
      expect(endText(approval({ endsAt: end }), end)).toBe(`Ended ${moment}`);
    });
  });

  it("keep an ended one's end when only its shells box changes", () => {
    const end = endOfDay("2026-12-20");
    const draft = { ...editDraft(approval({ endsAt: end, ended: true })), shells: true };
    expect(draftError(draft, end + 86_400)).toBeNull();
    expect(draftEnd(draft)).toBe(end);
  });

  it("refuse a last day past what an end date can be", () => {
    const now = new Date(2026, 11, 16, 15).getTime() / 1000;
    const draft = { group: "dev", existing: false, ends: true, shells: false, endsAt: null };
    expect(endOfDay("2106-02-05")).toBeLessThanOrEqual(LATEST_END);
    expect(draftError({ ...draft, day: "2106-02-05" }, now)).toBeNull();
    expect(draftError({ ...draft, day: "2106-02-08" }, now)).toBe("Choose a last day no later than 2106-02-05.");
    expect(draftError({ ...draft, day: "9999-12-31" }, now)).toBe("Choose a last day no later than 2106-02-05.");
  });

  it("say one has ended once its end passes, without being read again", () => {
    const end = endOfDay("2026-12-20");
    const day = new Date(2026, 11, 20).toLocaleDateString(undefined, { dateStyle: "medium" });
    const live = approval({ endsAt: end });
    expect(endText(live, end - 1)).toBe(`Until the end of ${day}`);
    expect(endText(live, end)).toBe(`Ended after ${day}`);
    expect(unattendedText([live], end - 1)).toBe("Works unattended in Dev");
    expect(unattendedText([live], end)).toBeNull();
  });

  it("show one this version can't read as allowing nothing", () => {
    const unreadable = approval({ readable: false });
    expect(endText(unreadable)).toBe("This version of keefast can't read it, so it allows nothing");
    expect(unattendedText([unreadable])).toBeNull();
  });

  it("make the row name the Groups inside an approved one that ask all the same", () => {
    expect(
      unattendedText([
        approval({ path: "", group: "root" }),
        approval({ path: "Dev/CI", group: "ci", ended: true }),
        approval({ path: "Personal", group: "personal", readable: false }),
        approval({ path: "Agents", group: "agents", inScope: false, ended: true }),
      ]),
    ).toBe("Works unattended in Whole Vault, except Dev/CI, Personal");
    expect(unattendedText([approval({ path: "Dev" }), approval({ path: "Dev2", group: "dev2", ended: true })])).toBe("Works unattended in Dev");
  });
});
