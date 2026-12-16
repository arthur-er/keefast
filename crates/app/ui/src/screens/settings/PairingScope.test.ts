import { describe, expect, it } from "vitest";

import type { AgentSettingsView } from "@/bindings";

import { isWholeVault, scopeMarks, scopeSummary, toggleGroup } from "./PairingScope";

const settings: AgentSettingsView = {
  agentGroup: "agents",
  agentGroupName: "Agents",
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
});
