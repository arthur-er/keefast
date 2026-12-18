import { describe, expect, it } from "vitest";

import type { AgentActivityRecord } from "@/bindings";

import { claimText, describeActivity, filterActivity, NO_FILTER, pairingsIn, ruleText } from "./activity";

function record(overrides: Partial<AgentActivityRecord>): AgentActivityRecord {
  return {
    time: 1_900_000_000,
    pairing: "claude",
    kind: "agent",
    action: "use",
    entryUuid: "00".repeat(16),
    entryTitle: "GitHub",
    program: "gh",
    method: null,
    httpHost: null,
    field: null,
    outcome: "allowed",
    reason: null,
    decidedBy: null,
    claimedFor: null,
    tool: null,
    source: null,
    approver: null,
    ...overrides,
  };
}

const RUN = record({});
const HTTP = record({ action: "http_request", program: null, method: "GET", httpHost: "api.github.com" });
const CREATE = record({ pairing: "codex", action: "create", entryTitle: "Database", program: null });
const REVEAL = record({ action: "reveal", entryTitle: "Wallet", program: null, field: "password", outcome: "denied", reason: "denied once at a prompt" });
const ALL = [RUN, HTTP, CREATE, REVEAL];

describe("the Activity view", () => {
  it("says what each kind of request asked for", () => {
    expect(ALL.map(describeActivity)).toEqual([
      "Run gh with “GitHub”",
      "GET api.github.com with “GitHub”",
      "Create “Database”",
      "Reveal password of “Wallet”",
    ]);
    expect(describeActivity(record({ action: "list", entryTitle: null, program: null }))).toBe("List its secrets");
    expect(describeActivity(record({ action: "store", entryTitle: "Database", program: null, field: "Stripe key" }))).toBe("Store Stripe key in “Database”");
    expect(describeActivity(record({ action: "other", entryTitle: "Database", program: null }))).toBe("Something with “Database”");
  });

  it("says what a Gateway did with an Entry", () => {
    const gateway = { pairing: "agentes", kind: "gateway", program: null } as const;
    expect(describeActivity(record({ ...gateway, action: "resolve" }))).toBe("Resolve the value of “GitHub”");
    expect(describeActivity(record({ ...gateway, action: "create_login" }))).toBe("Create the login “GitHub”");
    expect(describeActivity(record({ ...gateway, action: "update_login" }))).toBe("Change the login “GitHub”");
    expect(describeActivity(record({ ...gateway, action: "resolve", entryTitle: null, outcome: "denied", reason: "not found" }))).toBe("Resolve the value of an Entry");
  });

  it("says what became of a tool's pairing request, the tool and its address as the request claimed", () => {
    const request = { pairing: "Cursor", entryUuid: null, entryTitle: null, program: null, tool: "cursor", source: "192.0.2.7" } as const;
    expect(describeActivity(record({ ...request, action: "pairing_request", approver: "laptop" }))).toBe(
      "Ask to pair cursor (claimed, unverified) from 192.0.2.7, answered on the Approver laptop",
    );
    expect(describeActivity(record({ ...request, action: "pair", approver: "laptop" }))).toBe(
      "Pair cursor (claimed, unverified) from 192.0.2.7, once it took its token, as the Approver laptop chose",
    );
    expect(describeActivity(record({ ...request, action: "pair", source: null, approver: null }))).toBe("Pair cursor (claimed, unverified), once it took its token");
  });

  it("counts the pairing requests nobody approved in one record, its reason giving how many", () => {
    const counted = record({
      action: "pairing_request",
      pairing: "",
      entryUuid: null,
      entryTitle: null,
      program: null,
      tool: null,
      source: null,
      approver: null,
      outcome: "denied",
      reason: "40 pairing requests refused or left unanswered",
    });
    expect(describeActivity(counted)).toBe("Pairing requests nobody approved");
  });

  it("marks whom a Gateway said it was for as its unverified claim, ahead of the claim", () => {
    expect(claimText(record({ claimedFor: { agent: "researcher", person: "ana", run: "r-42" } }))).toBe(
      "Claimed, unverified: for agent researcher, person ana, run r-42",
    );
    expect(claimText(record({ claimedFor: { agent: null, person: "ana", run: null } }))).toBe("Claimed, unverified: for person ana");
    expect(claimText(record({}))).toBeNull();
    // However long the claim, the mark comes first.
    expect(claimText(record({ claimedFor: { agent: " ".repeat(256), person: null, run: "x".repeat(256) } }))).toMatch(
      /^Claimed, unverified: /,
    );
  });

  it("filters by pairing, Entry and outcome together", () => {
    expect(filterActivity(ALL, NO_FILTER)).toEqual(ALL);
    expect(filterActivity(ALL, { ...NO_FILTER, pairing: "codex" })).toEqual([CREATE]);
    expect(filterActivity(ALL, { ...NO_FILTER, entry: "git" })).toEqual([RUN, HTTP]);
    expect(filterActivity(ALL, { ...NO_FILTER, outcome: "denied" })).toEqual([REVEAL]);
    expect(filterActivity(ALL, { pairing: "claude", entry: "wallet", outcome: "allowed" })).toEqual([]);
  });

  it("says a use was allowed by a Standing approval, or by another rule no prompt answered", () => {
    expect(ruleText(record({ decidedBy: "standingApproval" }))).toBe("by Standing approval");
    expect(ruleText(record({ decidedBy: "agentAccessDecision" }))).toBe("by a remembered Agent access decision");
    expect(ruleText(record({ decidedBy: "defaultAgentPolicy", outcome: "denied" }))).toBe("by the Default agent policy");
    // Always ask is named beside the reason, which tells the answer at its prompt.
    expect(ruleText(record({ decidedBy: "alwaysAsk", reason: "allowed once at a prompt" }))).toBe("by Always ask");
    // A prompt's answer is told by the record's reason; a list has no rule.
    expect(ruleText(record({ decidedBy: "prompt", reason: "allowed once at a prompt" }))).toBeNull();
    expect(ruleText(record({ action: "list", entryTitle: null, program: null }))).toBeNull();
  });

  it("offers each pairing the records name once", () => {
    expect(pairingsIn(ALL)).toEqual(["claude", "codex"]);
  });
});
