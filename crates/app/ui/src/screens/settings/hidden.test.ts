import { describe, expect, it } from "vitest";

import { agentsInUse, groupHiddenFromAgents, hiddenGroups, showsGroupHiddenItem } from "./hidden";

const groups = [
  { id: "root", name: "Vault", path: "", depth: 0 },
  { id: "dev", name: "Dev", path: "Dev", depth: 1 },
  { id: "github", name: "GitHub", path: "Dev/GitHub", depth: 2 },
  { id: "ci", name: "CI", path: "Dev/GitHub/CI", depth: 3 },
  { id: "npm", name: "npm", path: "Dev/npm", depth: 2 },
  { id: "personal", name: "Personal", path: "Personal", depth: 1 },
];

describe("Groups Hidden from Agents", () => {
  it("are the Groups marked and every Group below one, at any depth", () => {
    expect([...hiddenGroups({ groups, hiddenGroups: ["github"] })].sort()).toEqual(["ci", "github"]);
    expect([...hiddenGroups({ groups, hiddenGroups: ["dev"] })].sort()).toEqual(["ci", "dev", "github", "npm"]);
  });

  it("tell a Group marked itself from one hidden by a Group above it", () => {
    const settings = { groups, hiddenGroups: ["github"] };
    expect(groupHiddenFromAgents(settings, "github")).toBe("marked");
    expect(groupHiddenFromAgents(settings, "ci")).toBe("byGroup");
    expect(groupHiddenFromAgents(settings, "npm")).toBe("no");
  });

  it("are none when nothing is marked", () => {
    expect(hiddenGroups({ groups, hiddenGroups: [] }).size).toBe(0);
  });
});

describe("where the Hidden from Agents mark shows", () => {
  const none = { agentGroup: null, pairings: [], gateways: [], groups, hiddenGroups: [] };
  const pairing = { id: "p1", name: "claude", group: "claude", scope: [], canCreate: false, mayWriteInScope: false, needsNewSubgroup: null, needsNewName: null };

  it("is every Vault where Agents are in use: one with an Agent group, an Agent pairing or a Gateway pairing", () => {
    expect(agentsInUse({ ...none, agentGroup: "agents" })).toBe(true);
    expect(agentsInUse({ ...none, pairings: [pairing] })).toBe(true);
    expect(agentsInUse({ ...none, gateways: [pairing] })).toBe(true);
    expect(agentsInUse(none)).toBe(false);
  });

  it("puts a Group's menu item on every Group where Agents are in use, and on one hidden anywhere, so it can be cleared", () => {
    expect(showsGroupHiddenItem({ ...none, agentGroup: "agents" }, "npm")).toBe(true);
    expect(showsGroupHiddenItem(none, "npm")).toBe(false);
    expect(showsGroupHiddenItem({ ...none, hiddenGroups: ["github"] }, "github")).toBe(true);
    expect(showsGroupHiddenItem({ ...none, hiddenGroups: ["github"] }, "ci")).toBe(true);
    expect(showsGroupHiddenItem({ ...none, hiddenGroups: ["github"] }, "npm")).toBe(false);
  });
});
