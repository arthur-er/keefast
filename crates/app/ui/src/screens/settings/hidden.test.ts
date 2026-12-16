import { describe, expect, it } from "vitest";

import { groupHiddenFromAgents, hiddenGroups } from "./hidden";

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
