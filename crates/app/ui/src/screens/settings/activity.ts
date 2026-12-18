// What the Activity view shows of a Headless host's audit log (ADR 0012 "Audit"): each record
// as a sentence, the rule that decided it, such as a Standing approval (ADR 0016), with whom a
// Gateway said it was for (ADR 0015), what became of a tool's pairing request (ticket #225), and
// the filters by pairing, Entry and outcome.

import type { AgentActivityClaim, AgentActivityRecord } from "@/bindings";

export type OutcomeFilter = "all" | "allowed" | "denied";

export interface ActivityFilter {
  /** An Agent pairing's name, or "" for all. */
  pairing: string;
  /** Text an Entry's title contains, any case; "" for all. */
  entry: string;
  outcome: OutcomeFilter;
}

export const NO_FILTER: ActivityFilter = { pairing: "", entry: "", outcome: "all" };

export function filterActivity(records: readonly AgentActivityRecord[], filter: ActivityFilter): AgentActivityRecord[] {
  const entry = filter.entry.trim().toLowerCase();
  return records.filter(
    (record) =>
      (filter.pairing === "" || record.pairing === filter.pairing) &&
      (filter.outcome === "all" || record.outcome === filter.outcome) &&
      (entry === "" || (record.entryTitle ?? "").toLowerCase().includes(entry)),
  );
}

/** The pairings the records name, sorted, for the pairing filter. */
export function pairingsIn(records: readonly AgentActivityRecord[]): string[] {
  return [...new Set(records.map((record) => record.pairing))].sort((a, b) => a.localeCompare(b));
}

/** What the Agent asked to do, as a short phrase; the outcome says whether it could. */
export function describeActivity(record: AgentActivityRecord): string {
  const entry = record.entryTitle ? `“${record.entryTitle}”` : "an Entry";
  switch (record.action) {
    case "list":
      return "List its secrets";
    case "use":
      return `Run ${record.program ?? "a program"} with ${entry}`;
    case "http_request":
      return `${record.method ?? "Send"} ${record.httpHost ?? "a host"} with ${entry}`;
    case "create":
      return `Create ${entry}`;
    case "store":
      return `Store ${record.field ?? "a value"} in ${entry}`;
    case "reveal":
      return `Reveal ${record.field ?? "a value"} of ${entry}`;
    case "resolve":
      return `Resolve the value of ${entry}`;
    case "create_login":
      return `Create the login ${entry}`;
    case "update_login":
      return `Change the login ${entry}`;
    case "pairing_request":
      // With no tool, a count of requests refused at once or left unanswered, which the reason
      // gives.
      return record.tool
        ? `Ask to pair ${requester(record)}${record.approver ? `, answered on the Approver ${record.approver}` : ""}`
        : "Pairing requests nobody approved";
    case "pair":
      return `Pair ${requester(record)}, once it took its token${record.approver ? `, as the Approver ${record.approver} chose` : ""}`;
    case "other":
      return record.entryTitle ? `Something with ${entry}` : "Something keefast doesn't know";
  }
}

/** The tool a pairing request named, and the address it came from: what it says it is, which
 * keefast can't verify. */
function requester(record: AgentActivityRecord): string {
  const tool = record.tool ? `${record.tool} (claimed, unverified)` : "a tool";
  return record.source ? `${tool} from ${record.source}` : tool;
}

/** The rule that allowed or denied a use, when it wasn't an answer at a prompt, which the
 * record's reason says: null for those, and for what no rule decides, such as a list. */
export function ruleText(record: AgentActivityRecord): string | null {
  switch (record.decidedBy) {
    case "alwaysAsk":
      return "by Always ask";
    case "standingApproval":
      return "by Standing approval";
    case "agentAccessDecision":
      return "by a remembered Agent access decision";
    case "defaultAgentPolicy":
      return "by the Default agent policy";
    default:
      return null;
  }
}

/** Whom a Gateway said the request was for, part by part: `agent accountant, run run_8f30`.
 * Null when it named nobody. A record, or a Gateway's prompt. */
export function claimParts(record: { claimedFor: AgentActivityClaim | null }): string | null {
  const claim = record.claimedFor;
  if (!claim) return null;
  const parts = (["agent", "person", "run"] as const).flatMap((part) => (claim[part] ? [`${part} ${claim[part]}`] : []));
  return parts.length > 0 ? parts.join(", ") : null;
}

/** Whom a Gateway said the request was for: its own claim, which keefast can't verify, marked
 * so ahead of the claim, which the gateway writes, so that no claim can push the mark out of
 * sight. Null when it named nobody. */
export function claimText(record: { claimedFor: AgentActivityClaim | null }): string | null {
  const parts = claimParts(record);
  return parts && `Claimed, unverified: for ${parts}`;
}
