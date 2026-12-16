// What Vault settings → Agents shows of an Agent pairing's Standing approvals (ADR 0016): the
// Groups it may use unattended, each with its end date and its shells box, and the Groups a new
// one can go on: those the pairing reaches.
//
// An end date is a day the user picks. The approval allows through the end of that day in this
// computer's time zone: it is stored as the instant the next day starts here, which every host
// compares with its own clock, whatever its time zone.

import type { AgentPairingView, AgentSettingsView, ScopeGroup, StandingApprovalView } from "@/bindings";

import { isWholeVault, scopeMarks } from "./PairingScope";

/** The Groups a Standing approval can go on for `pairing`: those it reaches, in tree order. */
export function approvableGroups(settings: AgentSettingsView, pairing: AgentPairingView): ScopeGroup[] {
  if (isWholeVault(settings, pairing.scope)) return settings.groups;
  const marks = scopeMarks(settings, pairing.group, pairing.scope);
  return settings.groups.filter((group) => (marks.get(group.id) ?? "out") !== "out");
}

/** A Group as an approval names it: its path from the root, the Whole Vault for the root. */
export function groupLabel(path: string | null): string {
  if (path === null) return "A Group no longer in the Vault";
  return path === "" ? "Whole Vault" : path;
}

const pad = (n: number) => String(n).padStart(2, "0");

/** `YYYY-MM-DD` of `date`, here. */
function localDay(date: Date): string {
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

/** Whether `text` is a real day written `YYYY-MM-DD`. */
export function validDay(text: string): boolean {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(text);
  if (!match) return false;
  const [, year, month, day] = match.map(Number) as [number, number, number, number];
  const date = new Date(year, month - 1, day);
  return date.getFullYear() === year && date.getMonth() === month - 1 && date.getDate() === day;
}

/** The end of the day `day` (`YYYY-MM-DD`) here, in seconds since 1970 UTC: the instant the
 * next day starts, from which the approval no longer allows. */
export function endOfDay(day: string): number {
  const [year, month, date] = day.split("-").map(Number) as [number, number, number];
  return Math.floor(new Date(year, month - 1, date + 1).getTime() / 1000);
}

/** The last day, here, an approval ending at `endsAt` allows: the day before the one that
 * instant starts, or its own day if it falls within it. */
export function lastDay(endsAt: number): string {
  return localDay(new Date((endsAt - 1) * 1000));
}

/** `YYYY-MM-DD` here `days` days after `from` (seconds). */
export function dayIn(days: number, from = Date.now() / 1000): string {
  const date = new Date(from * 1000);
  return localDay(new Date(date.getFullYear(), date.getMonth(), date.getDate() + days));
}

/** How long an approval lasts, as its row says it. */
export function endText(approval: Pick<StandingApprovalView, "endsAt" | "ended">): string {
  if (approval.endsAt === null) return "No end date";
  const day = new Date((approval.endsAt - 1) * 1000).toLocaleDateString(undefined, { dateStyle: "medium" });
  return approval.ended ? `Ended after ${day}` : `Until the end of ${day}`;
}

/** Whether an approval still lets the pairing work unattended. */
export function inForce(approval: StandingApprovalView): boolean {
  return approval.inScope && !approval.ended;
}

/** What a pairing's row says of its Standing approvals, or null when none is in force. */
export function unattendedText(approvals: readonly StandingApprovalView[]): string | null {
  const live = approvals.filter(inForce);
  if (live.length === 0) return null;
  return `Works unattended in ${live.map((approval) => groupLabel(approval.path)).join(", ")}`;
}
