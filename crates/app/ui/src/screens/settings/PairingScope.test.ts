import { describe, expect, it } from "vitest";

import type { AgentSettingsView } from "@/bindings";

import { isWholeVault, scopeMarks, scopeSummary, setWholeVault, toggleGroup } from "./PairingScope";

const settings: AgentSettingsView = {
  agentGroup: "agents",
  agentGroupName: "Agents",
  defaultAgentPolicy: "ask",
  groups: [
    { id: "root", name: "Vault", path: "", depth: 0 },
    { id: "agents", name: "Agents", path: "Agents", depth: 1 },
    { id: "own", name: "bot", path: "Agents/bot", depth: 2 },
    { id: "below-own", name: "notes", path: "Agents/bot/notes", depth: 3 },
    { id: "dev", name: "Dev", path: "Dev", depth: 1 },
    { id: "github", name: "GitHub", path: "Dev/GitHub", depth: 2 },
    { id: "ci", name: "CI", path: "Dev/GitHub/CI", depth: 3 },
    { id: "personal", name: "Personal", path: "Personal", depth: 1 },
  ],
  pairings: [],
  gateways: [],
  hiddenGroups: [],
};

describe("a Pairing scope being picked", () => {
  it("marks the own subgroup, the Groups given and the Groups inside either", () => {
    const marks = scopeMarks(settings, "own", ["github"]);

    expect(Object.fromEntries(marks)).toEqual({
      root: "out",
      agents: "out",
      own: "own",
      "below-own": "inside",
      dev: "out",
      github: "given",
      ci: "inside",
      personal: "out",
    });
  });

  it("drops the Groups inside one when it is given, and takes one back alone", () => {
    expect(toggleGroup(settings, ["ci", "personal"], "dev", true)).toEqual(["personal", "dev"]);
    expect(toggleGroup(settings, ["dev", "personal"], "dev", false)).toEqual(["personal"]);
  });

  it("is the Whole Vault when it holds the root Group", () => {
    expect(isWholeVault(settings, ["root"])).toBe(true);
    expect(isWholeVault(settings, ["dev"])).toBe(false);
    expect(scopeSummary(settings, "own", ["root"])).toBe("Reaches the Whole Vault");
  });

  it("is summed up by the paths it reaches, the own subgroup first, skipping Groups gone", () => {
    expect(scopeSummary(settings, "own", ["personal", "gone", "github"])).toBe("Reaches Agents/bot, Personal, Dev/GitHub");
  });

  it("gives back the Groups chosen before when the Whole Vault is unticked", () => {
    const whole = setWholeVault(settings, ["dev", "personal"], true);
    expect(isWholeVault(settings, whole)).toBe(true);
    expect(setWholeVault(settings, whole, false)).toEqual(["dev", "personal"]);
  });

  it("marks the own subgroup as its own only while it is in the Agent group", () => {
    const moved: AgentSettingsView = {
      ...settings,
      groups: [
        { id: "root", name: "Vault", path: "", depth: 0 },
        { id: "agents", name: "Agents", path: "Agents", depth: 1 },
        { id: "personal", name: "Personal", path: "Personal", depth: 1 },
        { id: "own", name: "bot", path: "Personal/bot", depth: 2 },
        { id: "below-own", name: "notes", path: "Personal/bot/notes", depth: 3 },
        { id: "dev", name: "Dev", path: "Dev", depth: 1 },
      ],
    };

    const marks = scopeMarks(moved, "own", ["dev"]);

    expect(marks.get("own")).toBe("out");
    expect(marks.get("below-own")).toBe("out");
    expect(scopeSummary(moved, "own", ["dev"])).toBe("Reaches Dev");
    expect(scopeMarks(moved, "own", ["personal"]).get("own")).toBe("inside");
  });

  it("never shows a Group Hidden from Agents, or one below it, as reached, the Whole Vault's included", () => {
    const hidden: AgentSettingsView = { ...settings, hiddenGroups: ["github"] };

    const marks = scopeMarks(hidden, "own", ["dev"]);

    expect(marks.get("dev")).toBe("given");
    expect(marks.get("github")).toBe("hidden");
    expect(marks.get("ci")).toBe("hidden");
    expect(marks.get("personal")).toBe("out");
    expect(scopeMarks(hidden, "own", ["root"]).get("ci")).toBe("hidden");
  });

  it("marks a Group Hidden from Agents that the scope holds apart, so it shows ticked and can be taken out", () => {
    const hidden: AgentSettingsView = { ...settings, hiddenGroups: ["github"] };

    const marks = scopeMarks(hidden, "own", ["github"]);

    expect(marks.get("github")).toBe("hiddenGiven");
    expect(marks.get("ci")).toBe("hidden");
    expect(marks.get("dev")).toBe("out");
    expect(scopeMarks(hidden, "own", ["root", "github"]).get("github")).toBe("hiddenGiven");
  });

  it("names no Group Hidden from Agents among the Groups a pairing reaches", () => {
    const hidden: AgentSettingsView = { ...settings, hiddenGroups: ["github", "own"] };

    expect(scopeSummary(hidden, "own", ["github", "personal"])).toBe("Reaches Personal");
    expect(scopeSummary(hidden, "own", ["github"])).toBe("Reaches nothing");
    expect(scopeSummary(hidden, "own", ["root"])).toBe("Reaches the Whole Vault");
    expect(scopeSummary({ ...settings, hiddenGroups: ["root"] }, "own", ["root"])).toBe("Reaches nothing");
  });
});
